//! Disposable repositories for the committed-records publication and recovery commands.

mod common;

use common::{TestEnv, git_fixture};
use std::fs;
use std::path::{Path, PathBuf};

struct Publisher {
    env: TestEnv,
    source: PathBuf,
    remote: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

impl Publisher {
    fn new() -> Self {
        use std::os::unix::fs::DirBuilderExt;

        let env = TestEnv::new();
        let source = env.home.path().join("source");
        let remote = env.home.path().join("origin");
        let state = env.home.path().join("publisher");
        let config = env.home.path().join("publisher.toml");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&remote).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
        let publisher = Self {
            env,
            source,
            remote,
            state,
            config,
        };
        publisher.git(&publisher.source, &["init", "-q", "-b", "main"]);
        publisher.git(&publisher.remote, &["init", "-q", "-b", "main"]);
        for dir in [&publisher.source, &publisher.remote] {
            git_fixture::assert_repo(publisher.env.home.path(), dir);
        }
        publisher.git(
            &publisher.remote,
            &["config", "receive.denyCurrentBranch", "ignore"],
        );
        publisher.git(
            &publisher.source,
            &["remote", "add", "origin", &publisher.url()],
        );
        publisher.commit(&publisher.source, "chore: initial records");
        publisher.git(
            &publisher.source,
            &["push", "--no-verify", "origin", "main"],
        );
        let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
        fs::write(
            &publisher.config,
            format!(
                "source = {:?}\nstate_dir = {:?}\norigin = {:?}\nhost = {:?}\n",
                publisher.source.to_str().unwrap(),
                publisher.state.to_str().unwrap(),
                publisher.url(),
                host.trim(),
            ),
        )
        .unwrap();
        publisher
    }

    fn url(&self) -> String {
        format!("file://{}", self.remote.display())
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = git_fixture::command(self.env.home.path(), dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, dir: &Path, subject: &str) -> String {
        self.git(dir, &["commit", "--allow-empty", "-qm", subject]);
        self.tip(dir)
    }

    fn tip(&self, dir: &Path) -> String {
        self.git(dir, &["rev-parse", "refs/heads/main"])
    }

    fn command(&self) -> std::process::Command {
        let mut cmd = self.env.raw(&self.source);
        cmd.args(["records", "push", "--config"]).arg(&self.config);
        cmd
    }

    fn publish(&self) -> serde_json::Value {
        let out = self.command().output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn refuse(&self, detail: &str) {
        let out = self.command().output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(common::err_detail(&out).contains(detail), "{out:?}");
    }
}

#[test]
fn publication_preserves_source_and_confirms_only_pinned_main() {
    let p = Publisher::new();
    let old_remote = p.tip(&p.remote);
    let new = p.commit(&p.source, "chore: task record");
    fs::write(p.source.join("draft.md"), "private draft\n").unwrap();
    p.git(&p.source, &["add", "draft.md"]);
    p.git(&p.source, &["tag", "private-pin"]);
    let index = fs::read(p.source.join(".git/index")).unwrap();
    let config = fs::read(p.source.join(".git/config")).unwrap();

    let published = p.publish();
    assert_eq!(published["status"], "published");
    assert_eq!(published["revision"], new);
    assert_eq!(p.tip(&p.remote), new);
    assert_eq!(p.git(&p.remote, &["tag", "-l"]), "");
    assert_eq!(
        p.git(&p.source, &["rev-parse", "refs/remotes/origin/main"]),
        old_remote
    );
    assert_eq!(fs::read(p.source.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(p.source.join(".git/config")).unwrap(), config);
    assert_eq!(
        fs::read_to_string(p.source.join("draft.md")).unwrap(),
        "private draft\n"
    );
    assert_eq!(p.publish()["status"], "already-current");
}

#[test]
fn publication_refuses_an_effective_push_destination_override() {
    let p = Publisher::new();
    let old = p.tip(&p.remote);
    p.commit(&p.source, "chore: new records");
    p.git(
        &p.source,
        &["config", "remote.origin.pushurl", "file:///other-target"],
    );
    p.refuse("effective origin");
    p.git(&p.source, &["config", "--unset", "remote.origin.pushurl"]);
    let override_key = "url.file:///other-target.pushInsteadOf";
    p.git(&p.source, &["config", override_key, &p.url()]);
    p.refuse("effective origin");
    assert_eq!(p.tip(&p.remote), old);
}

#[test]
fn rejected_publication_preserves_previous_confirmation() {
    let p = Publisher::new();
    p.publish();
    let receipt = fs::read(p.state.join("push.json")).unwrap();
    let remote = p.commit(&p.remote, "chore: independent remote record");
    p.commit(&p.source, "chore: independent local record");

    p.refuse("fast-forward");
    assert_eq!(p.tip(&p.remote), remote);
    assert_eq!(fs::read(p.state.join("push.json")).unwrap(), receipt);
}

#[test]
fn missing_source_object_never_updates_the_remote() {
    let p = Publisher::new();
    let old = p.tip(&p.remote);
    let new = p.commit(&p.source, "chore: missing record object");
    fs::remove_file(
        p.source
            .join(".git/objects")
            .join(&new[..2])
            .join(&new[2..]),
    )
    .unwrap();
    let out = p.command().output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(p.tip(&p.remote), old);
    assert!(!p.state.join("push.json").exists());
}

#[test]
fn an_unacknowledged_push_is_confirmed_by_reading_the_destination() {
    use std::os::unix::fs::PermissionsExt;

    let p = Publisher::new();
    let new = p.commit(&p.source, "chore: records before a lost acknowledgement");
    let wrapper = p.env.fake_bin().join("git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
for arg in "$@"; do
    if [ "$arg" = push ]; then
        command -p git "$@" || exit $?
        exit 1
    fi
done
exec /bin/git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(p.publish()["revision"], new);
    assert_eq!(p.tip(&p.remote), new);
}

#[test]
fn overlapping_publisher_invocations_cannot_change_state() {
    let p = Publisher::new();
    let original = p.publish();
    p.commit(
        &p.source,
        "chore: records while another invocation holds the lock",
    );
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(p.state.join("publish.lock"))
        .unwrap();
    lock.try_lock().unwrap();

    p.refuse("publisher lock");
    assert_eq!(p.tip(&p.remote), original["revision"]);
    drop(lock);
    assert_eq!(p.publish()["status"], "published");
}

#[test]
fn staging_with_alternate_object_storage_is_refused() {
    let p = Publisher::new();
    p.publish();
    let alternates = p.state.join("stage.git/objects/info/alternates");
    fs::write(
        &alternates,
        format!("{}\n", p.source.join(".git/objects").display()),
    )
    .unwrap();
    p.refuse("alternate object storage");
}

#[test]
fn a_remote_main_deleted_before_advertisement_is_not_recreated() {
    use std::os::unix::fs::PermissionsExt;

    let p = Publisher::new();
    p.publish();
    let receipt = fs::read(p.state.join("push.json")).unwrap();
    p.commit(&p.source, "chore: incoming records");
    let wrapper = p.env.fake_bin().join("git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
for arg in "$@"; do
    if [ "$arg" = push ]; then
        target="$FIXTURE_RACING_REMOTE"
        [ "$(/bin/git -C "$target" rev-parse --show-toplevel)" = "$target" ] &&
        [ "$(/bin/git -C "$target" rev-parse --absolute-git-dir)" = "$target/.git" ] &&
        /bin/git -C "$target" update-ref -d refs/heads/main || exit 1
        break
    fi
done
exec /bin/git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();

    let out = p
        .command()
        .env("FIXTURE_RACING_REMOTE", &p.remote)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let advertised = git_fixture::command(p.env.home.path(), &p.remote)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/main"])
        .status()
        .unwrap();
    assert!(!advertised.success());
    assert_eq!(fs::read(p.state.join("push.json")).unwrap(), receipt);
}

#[test]
fn warm_staging_does_not_mask_a_missing_source_blob() {
    let p = Publisher::new();
    fs::write(p.source.join("record.md"), "committed task bytes").unwrap();
    p.git(&p.source, &["add", "record.md"]);
    p.commit(&p.source, "chore: staged copy of a task blob");
    let blob = p.git(&p.source, &["rev-parse", "HEAD:record.md"]);
    p.publish();
    let receipt = fs::read(p.state.join("push.json")).unwrap();
    fs::remove_file(
        p.source
            .join(".git/objects")
            .join(&blob[..2])
            .join(&blob[2..]),
    )
    .unwrap();

    p.refuse("source connectivity");
    assert_eq!(fs::read(p.state.join("push.json")).unwrap(), receipt);
}

#[test]
fn a_git_config_rewrite_during_publication_cannot_redirect_the_transfer() {
    use std::os::unix::fs::PermissionsExt;

    let p = Publisher::new();
    let unauthorized = p.env.home.path().join("second-remote");
    fs::create_dir(&unauthorized).unwrap();
    p.git(&unauthorized, &["init", "-q", "-b", "main"]);
    git_fixture::assert_repo(p.env.home.path(), &unauthorized);
    p.git(
        &unauthorized,
        &["config", "receive.denyCurrentBranch", "ignore"],
    );
    let original = p.tip(&p.remote);
    let committed = p.commit(&p.source, "chore: publish to the approved remote");
    let config = p.env.home.path().join("shared.gitconfig");
    fs::write(&config, "").unwrap();
    let wrapper = p.env.fake_bin().join("git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
for arg in "$@"; do
    if [ "$arg" = push ]; then
        /bin/git config --file "$FIXTURE_CONFIG" --add "url.$FIXTURE_OTHER.insteadOf" "$FIXTURE_APPROVED"
        break
    fi
done
exec /bin/git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();

    let out = p
        .command()
        .env("FIXTURE_CONFIG", &config)
        .env(
            "FIXTURE_OTHER",
            format!("file://{}", unauthorized.display()),
        )
        .env("FIXTURE_APPROVED", p.url())
        .env("GIT_CONFIG_GLOBAL", &config)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_ne!(original, committed);
    assert_eq!(p.tip(&p.remote), committed);
    let unauth_ref = git_fixture::command(p.env.home.path(), &unauthorized)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/main"])
        .status()
        .unwrap();
    assert!(!unauth_ref.success());
}

#[test]
fn a_recovered_publisher_reports_the_previous_confirmation_age() {
    let p = Publisher::new();
    let mut prior = p.publish();
    let receipt = p.state.join("push.json");
    prior["checked_at"] = "2000-01-01T00:00:00Z".into();
    fs::write(receipt, serde_json::to_vec(&prior).unwrap()).unwrap();

    let out = p.command().output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        result["previous_confirmation_age_seconds"]
            .as_i64()
            .unwrap()
            > 1_000_000
    );
}

#[test]
fn substituted_staging_refs_do_not_write_into_the_source() {
    use std::os::unix::fs::symlink;

    let p = Publisher::new();
    p.publish();
    let stage_refs = p.state.join("stage.git/refs");
    fs::rename(&stage_refs, p.state.join("saved-refs")).unwrap();
    let source_refs = p.source.join(".git/refs");
    symlink(&source_refs, &stage_refs).unwrap();

    let out = p.command().output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(!source_refs.join("records-publish/candidate").exists());
}

#[test]
fn the_ref_guard_preserves_the_source_pre_push_hook() {
    use std::os::unix::fs::PermissionsExt;

    let p = Publisher::new();
    let old = p.tip(&p.remote);
    p.commit(&p.source, "chore: source policy rejects this commit");
    let hook = p.source.join(".git/hooks/pre-push");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(
        &hook,
        r#"#!/bin/sh
[ "$1" = origin ] || exit 1
read -r local_ref local_oid remote_ref old_oid || exit 1
[ "$remote_ref" = refs/heads/main ] || exit 1
printf '%s\n' "$old_oid" > "$FIXTURE_HOOK_RECEIPT"
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    let hook_receipt = p.state.join("source-hook-ran");
    let out = p
        .command()
        .env("FIXTURE_HOOK_RECEIPT", &hook_receipt)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(fs::read_to_string(hook_receipt).unwrap().trim(), old);
    assert_eq!(p.tip(&p.remote), old);
}

#[test]
fn url_scoped_https_redirect_policy_cannot_override_the_transport_guard() {
    use std::os::unix::fs::PermissionsExt;

    let p = Publisher::new();
    let config = p.env.home.path().join("shared.gitconfig");
    fs::write(
        &config,
        "[http \"https://fixture.invalid/records.git\"]\nfollowRedirects = true\n",
    )
    .unwrap();
    let wrapper = p.env.fake_bin().join("git");
    fs::write(
        &wrapper,
        r#"#!/bin/bash
index=1
for arg in "$@"; do
    if [ "$arg" = ls-remote ]; then
        # Inspect the same pinned config and command flags without visiting the URL.
        effective=$(/bin/git "${@:1:index-1}" config --type=bool --get-urlmatch http.followRedirects https://fixture.invalid/records.git)
        [ "$effective" = false ] || exit 1
        break
    fi
    index=$((index + 1))
done
exec /bin/git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();

    let out = p
        .command()
        .env("GIT_CONFIG_GLOBAL", config)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

struct BackupFixture {
    repo: Publisher,
    directory: PathBuf,
    config: PathBuf,
}

impl BackupFixture {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;

        let repo = Publisher::new();
        let directory = repo.env.home.path().join("backup-remote");
        fs::create_dir(&directory).unwrap();
        let config = repo.env.home.path().join("backup.toml");
        let rclone_config = directory.join("live-route");
        fs::write(&rclone_config, "drive").unwrap();
        let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
        fs::write(
            &config,
            format!(
                "host = {:?}\nsource = {:?}\nstate_dir = {:?}\nremote = 'crypt:records-backup'\nquota_remote = 'drive'\nrclone_config = {:?}\nreserve_bytes = 1000000\ncapacity_bytes = 2000000\n",
                host.trim(),
                repo.source.to_str().unwrap(),
                repo.state.to_str().unwrap(),
                rclone_config.to_str().unwrap(),
            ),
        ).unwrap();
        fs::write(directory.join("quota"), "2000000\n").unwrap();
        let bin = repo.env.fake_bin().join("rclone");
        fs::write(
            &bin,
            concat!(
                "#!/usr/bin/env python3\n",
                r#"
import json
import os
from pathlib import Path
import sys

root = Path(os.environ["FIXTURE_BACKUP_REMOTE"])
objects = root / "objects"
objects.mkdir(exist_ok=True)
trash = root / "trash"
trash.mkdir(exist_ok=True)
op, *args = sys.argv[1:]
route = root / "live-route"
if route.exists():
    effective_route = Path(os.environ["RCLONE_CONFIG"]).read_text().strip()
    if effective_route == "other":
        objects = root / "other-objects"
        objects.mkdir(exist_ok=True)
if op not in ("config", "about") and "FIXTURE_BACKUP_ACTUAL_CRYPT" in os.environ:
    os.execvp("env", ["env", "PATH=/usr/bin:/bin", "rclone", *sys.argv[1:]])
def object_path(argument):
    prefix = "crypt:records-backup/"
    assert argument.startswith(prefix), argument
    value = argument[len(prefix):]
    assert Path(value).name == value and value not in ("", "..", ".")
    return objects / value

if op == "config" and args == ["dump"]:
    backing = "drive" if "FIXTURE_BACKUP_ACTUAL_CRYPT" in os.environ else effective_route
    print(json.dumps({"crypt": {"type":"crypt", "remote": backing + ":vault"}, "drive":{"type":"drive"}, "other":{"type":"drive"}}))
elif op == "about":
    assert args == ["drive:", "--json"], args
    answers = (root / "quota").read_text().splitlines()
    answer = answers[0]
    if answer == "exact":
        staged = Path(os.environ["FIXTURE_BACKUP_STATE"]) / "pending"
        names = ["manifest.json"]
        if not any(p.suffix == ".bundle" for p in objects.iterdir()):
            names.append("bundle")
        sizes = [(staged / name).stat().st_size for name in names]
        free = 1000000 + sum(n + 32 + 16 * ((n + 65535) // 65536) for n in sizes)
    else:
        free = None if answer == "invalid" else int(answer)
    with (root / "quota-reads").open("a") as log:
        log.write(str(free) + "\n")
    print(json.dumps({"free": free}))
    if (root / "route-switch").exists():
        (root / "route-switch").unlink()
        route.write_text("other")
    if len(answers) > 1:
        (root / "quota").write_text("\n".join(answers[1:]))
elif op == "lsjson":
    assert args[-1] == "crypt:records-backup", args
    trashed = "--drive-trashed-only=true" in args
    entries = [{"Name": p.name, "Size": p.stat().st_size} for p in (trash if trashed else objects).iterdir()]
    if (root / "duplicate").exists():
        entries.append(entries[0])
    if (root / "duplicate-name").exists():
        name = (root / "duplicate-name").read_text()
        entries.append(next(entry for entry in entries if entry["Name"] == name))
    print(json.dumps(entries))
elif op == "copyto":
    source, dest = args[:2]
    assert ["--retries", "1", "--low-level-retries", "1"] == args[-4:]
    assert "--immutable" in args
    target = object_path(dest)
    if (root / "provider-refuses").exists():
        (root / "provider-refuses").unlink()
        sys.exit(5)
    with target.open("xb") as out:
        content = Path(source).read_bytes()
        if (root / "corrupt-upload").exists():
            content = content[:-1] + bytes([content[-1] ^ 1])
        out.write(content)
    with (root / "uploads").open("a") as log:
        log.write(target.name + "\n")
    if (root / "lost-ack").exists():
        (root / "lost-ack").unlink()
        sys.exit(5)
elif op == "cat":
    name = object_path(args[0])
    sys.stdout.buffer.write(name.read_bytes())
elif op == "deletefile":
    assert "--drive-use-trash=true" in args
    if (root / "deletion-refuses").exists():
        sys.exit(5)
    target = object_path(args[0])
    with (root / "pruned").open("a") as log:
        log.write(target.name + "\n")
    target.rename(trash / target.name)
else:
    raise AssertionError(sys.argv)
"#
            ),
        )
        .unwrap();
        fs::set_permissions(bin, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            repo,
            directory,
            config,
        }
    }

    fn cmd(&self, operation: &str) -> std::process::Command {
        let mut command = self.repo.env.raw(&self.repo.source);
        command
            .args(["records", operation, "--config"])
            .arg(&self.config)
            .env("FIXTURE_BACKUP_REMOTE", &self.directory)
            .env("FIXTURE_BACKUP_STATE", &self.repo.state);
        command
    }

    fn capture(&self) -> serde_json::Value {
        let out = self.cmd("backup").output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// Take `count` captures of distinct tips, oldest first.
    fn captures(&self, count: usize) -> Vec<String> {
        (0..count)
            .map(|_| {
                self.repo
                    .commit(&self.repo.source, "chore: new recovery point");
                self.capture()["capture"].as_str().unwrap().to_owned()
            })
            .collect()
    }

    fn roll(&self) {
        let config = fs::read_to_string(&self.config).unwrap();
        fs::write(&self.config, format!("rolling_retention = true\n{config}")).unwrap();
    }

    fn set_capacity(&self, bytes: u64) {
        let config = fs::read_to_string(&self.config).unwrap();
        let changed = config.replace(
            "capacity_bytes = 2000000",
            &format!("capacity_bytes = {bytes}"),
        );
        assert_ne!(config, changed);
        fs::write(&self.config, changed).unwrap();
    }

    fn refused(&self) -> String {
        let out = self.cmd("backup").output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        common::err_detail(&out)
    }

    /// Capture identifiers with both objects in `place` ("objects" or "trash").
    fn pairs(&self, place: &str) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.directory.join(place))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
            .chunks(2)
            .map(|pair| {
                let id = pair[0].strip_suffix(".bundle").unwrap();
                assert_eq!(pair[1], format!("{id}.json"));
                id.to_owned()
            })
            .collect()
    }

    fn charged(&self, place: &str) -> u64 {
        fs::read_dir(self.directory.join(place))
            .unwrap()
            .map(|entry| {
                let bytes = entry.unwrap().metadata().unwrap().len();
                bytes + 32 + 16 * bytes.div_ceil(65536)
            })
            .sum()
    }

    fn uploads(&self) -> usize {
        fs::read_to_string(self.directory.join("uploads"))
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }
}

#[test]
fn records_bundle_transfers_have_a_longer_deadline() {
    use std::os::unix::fs::PermissionsExt;

    let backup = BackupFixture::new();
    let timeout = backup.repo.env.fake_bin().join("timeout");
    fs::write(
        &timeout,
        r#"#!/bin/sh
set -eu
if [ "$3" = rclone ]; then
    case "$4" in
        copyto) object=$6 ;;
        cat) object=$5 ;;
        *) object= ;;
    esac
    printf '%s %s %s\n' "$2" "$4" "$object" >> "$FIXTURE_BACKUP_REMOTE/timeouts"
fi
exec /usr/bin/timeout "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(timeout, fs::Permissions::from_mode(0o700)).unwrap();

    let capture = backup.capture();
    let destination = backup.repo.env.home.path().join("cold-deadline-check");
    let restored = backup
        .cmd("restore")
        .args(["--capture", capture["capture"].as_str().unwrap()])
        .arg("--destination")
        .arg(destination)
        .output()
        .unwrap();
    assert!(restored.status.success(), "{restored:?}");

    let commands = fs::read_to_string(backup.directory.join("timeouts")).unwrap();
    let bundle_transfers = commands
        .lines()
        .filter(|line| line.ends_with(".bundle"))
        .collect::<Vec<_>>();
    assert!(
        bundle_transfers
            .iter()
            .any(|line| line.contains(" copyto "))
    );
    assert!(
        bundle_transfers
            .iter()
            .filter(|line| line.contains(" cat "))
            .count()
            >= 2
    );
    assert!(commands.lines().any(|line| line.starts_with("300s about ")));
    for line in commands.lines() {
        let deadline = if line.ends_with(".bundle") {
            "1800s "
        } else {
            "300s "
        };
        assert!(line.starts_with(deadline), "unexpected timeout: {line}");
    }
}

#[test]
fn encrypted_backup_restores_main_and_a_private_pin_without_origin() {
    use std::io::Write;

    let b = BackupFixture::new();
    let revision = b.repo.commit(&b.repo.source, "chore: captured records");
    b.repo.git(&b.repo.source, &["tag", "private"]);
    b.repo.git(
        &b.repo.source,
        &["update-ref", "refs/ops/index-health/undo", &revision],
    );
    let mut config = fs::OpenOptions::new().append(true).open(&b.config).unwrap();
    writeln!(config, "[refs]\n\"refs/tags/private\" = {revision:?}").unwrap();

    for name in [
        "records-restore-in-progress",
        "records-restore-in-progress-0",
    ] {
        b.repo.git(&b.repo.source, &["branch", name]);
        writeln!(config, "\"refs/heads/{name}\" = {revision:?}").unwrap();
    }

    let snapshot = b.capture();
    assert_eq!(snapshot["status"], "captured");
    assert_eq!(b.uploads(), 2);
    let refreshed = b.capture();
    assert_eq!(refreshed["status"], "already-verified");
    assert_eq!(b.uploads(), 2);
    assert_eq!(refreshed["captured_at"], snapshot["captured_at"]);

    let target = b.repo.env.home.path().join("cold");
    let out = b
        .cmd("restore")
        .args([
            "--capture",
            snapshot["capture"].as_str().unwrap(),
            "--destination",
        ])
        .arg(&target)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    git_fixture::assert_repo(b.repo.env.home.path(), &target);
    assert_eq!(b.repo.tip(&target), revision);
    assert_eq!(
        b.repo.git(&target, &["rev-parse", "refs/tags/private"]),
        revision
    );
    assert_eq!(
        b.repo.git(
            &target,
            &["for-each-ref", "--format=%(refname)", "refs/ops"]
        ),
        ""
    );
    assert_eq!(b.repo.git(&target, &["remote"]), "");
    for name in [
        "records-restore-in-progress",
        "records-restore-in-progress-0",
    ] {
        assert_eq!(
            b.repo
                .git(&target, &["rev-parse", &format!("refs/heads/{name}")]),
            revision
        );
    }
}

#[test]
fn the_manifest_rechecks_quota_and_reuses_verified_payload_on_retry() {
    let b = BackupFixture::new();
    fs::write(b.directory.join("quota"), "2000000\n999999").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(
        common::err_detail(&refused).contains("reserve"),
        "{refused:?}"
    );
    assert_eq!(b.uploads(), 1);

    fs::write(b.directory.join("quota"), "2000000\n").unwrap();
    let resumed = b.capture();
    assert_eq!(resumed["status"], "captured");
    assert_eq!(resumed["uploaded_objects"], 1);
    assert_eq!(resumed["verified_objects"], 2);
    assert_eq!(b.uploads(), 2);
}

#[test]
fn corrupt_remote_capture_never_creates_a_restore_destination() {
    let b = BackupFixture::new();
    let snapshot = b.capture();
    let id = snapshot["capture"].as_str().unwrap();
    fs::write(
        b.directory.join("objects").join(format!("{id}.bundle")),
        "corrupt",
    )
    .unwrap();
    let target = b.repo.env.home.path().join("cold");
    let out = b
        .cmd("restore")
        .args(["--capture", id, "--destination"])
        .arg(&target)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(!target.exists());
}

#[test]
fn quota_shortfall_never_uploads_a_payload_or_a_manifest() {
    let b = BackupFixture::new();
    fs::write(b.directory.join("quota"), "999999").unwrap();
    let out = b.cmd("backup").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(common::err_detail(&out).contains("reserve"), "{out:?}");
    assert_eq!(b.uploads(), 0);
}

#[test]
fn exact_drive_quota_fit_admits_both_objects_with_separate_queries() {
    let b = BackupFixture::new();
    fs::write(b.directory.join("quota"), "exact\n").unwrap();
    let capture = b.capture();
    assert_eq!(b.uploads(), 2);
    let reads = fs::read_to_string(b.directory.join("quota-reads")).unwrap();
    let free: Vec<u64> = reads.lines().map(|line| line.parse().unwrap()).collect();
    assert_eq!(free.len(), 2);
    let payload = capture["bytes"].as_u64().unwrap();
    assert_eq!(
        free[0] - free[1],
        payload + 32 + 16 * payload.div_ceil(65536)
    );
}

#[test]
fn a_retry_rechecks_invalid_quota_after_the_drive_refused_upload() {
    let b = BackupFixture::new();
    fs::write(b.directory.join("provider-refuses"), "").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(common::err_detail(&refused).contains("staged for reconciliation"));
    let draft = b.repo.state.join("pending/manifest.json");
    let pinned = fs::read(&draft).unwrap();
    assert_eq!(b.uploads(), 0);

    fs::write(b.directory.join("quota"), "invalid\n").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(common::err_detail(&refused).contains("valid free-byte count"));
    assert_eq!(b.uploads(), 0);
    assert_eq!(fs::read(&draft).unwrap(), pinned);

    fs::write(b.directory.join("quota"), "exact\n").unwrap();
    let capture = b.capture();
    let manifest: serde_json::Value = serde_json::from_slice(&pinned).unwrap();
    assert_eq!(capture["capture"], manifest["capture"]);
    assert_eq!(b.uploads(), 2);
    assert_eq!(
        fs::read_to_string(b.directory.join("quota-reads"))
            .unwrap()
            .lines()
            .count(),
        4
    );
}

#[test]
fn unknown_upload_reuses_payload_and_duplicate_listing_stops_writes() {
    let b = BackupFixture::new();
    fs::write(b.directory.join("lost-ack"), "").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert_eq!(b.uploads(), 1);
    fs::write(b.directory.join("duplicate"), "").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert!(common::err_detail(&refused).contains("duplicate backup object"));
    assert_eq!(b.uploads(), 1);
    fs::remove_file(b.directory.join("duplicate")).unwrap();
    assert_eq!(b.capture()["status"], "captured");
    assert_eq!(b.uploads(), 2);
}

#[test]
fn source_and_post_cutover_seed_hold_separate_pins_and_restore_earlier_points() {
    let b = BackupFixture::new();
    let seeded = b
        .repo
        .commit(&b.repo.source, "chore: private document revision");
    fs::write(b.repo.source.join("spec.md"), "English specifications\n").unwrap();
    b.repo.git(&b.repo.source, &["add", "spec.md"]);
    let document = b
        .repo
        .commit(&b.repo.source, "docs: preserve exact recovery document");
    b.repo.git(&b.repo.source, &["tag", "private-spec"]);
    let seed = b.repo.env.home.path().join("seed");
    b.repo.git(
        b.repo.env.home.path(),
        &[
            "clone",
            "--no-hardlinks",
            "--quiet",
            b.repo.source.to_str().unwrap(),
            seed.to_str().unwrap(),
        ],
    );
    git_fixture::assert_repo(b.repo.env.home.path(), &seed);
    let initial = fs::read_to_string(&b.config).unwrap();
    fs::write(
        &b.config,
        format!(
            "{initial}seed_repo = {:?}\n[refs]\n\"refs/tags/private-spec\" = {document:?}\n",
            seed.to_str().unwrap()
        ),
    )
    .unwrap();
    b.repo
        .git(&b.repo.source, &["tag", "--delete", "private-spec"]);
    b.repo.git(
        &b.repo.source,
        &["update-ref", "refs/ops/index-health/probe", &seeded],
    );
    let prior = b.capture();

    b.repo
        .commit(&b.repo.source, "chore: new main in active clone");
    b.repo.git(
        &b.repo.source,
        &["update-ref", "-d", "refs/ops/index-health/probe"],
    );
    let current = b.capture();
    assert_ne!(prior["capture"], current["capture"]);
    assert_eq!(current["refs"]["refs/tags/private-spec"], document);
    b.repo.git(&seed, &["tag", "--delete", "private-spec"]);
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert_eq!(b.uploads(), 4);

    let restore = b.repo.env.home.path().join("prior");
    let output = b
        .cmd("restore")
        .args([
            "--capture",
            prior["capture"].as_str().unwrap(),
            "--destination",
        ])
        .arg(&restore)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    git_fixture::assert_repo(b.repo.env.home.path(), &restore);
    assert_eq!(b.repo.tip(&restore), document);
    assert_eq!(
        b.repo
            .git(&restore, &["show", "refs/tags/private-spec:spec.md"]),
        "English specifications"
    );
}

fn sorted(ids: &[String]) -> Vec<String> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids
}

#[test]
fn rolling_retention_trashes_the_oldest_beyond_the_seven_newest() {
    let b = BackupFixture::new();
    b.roll();
    let ids = b.captures(7);
    assert!(b.pairs("trash").is_empty());

    b.repo.commit(&b.repo.source, "chore: eighth point");
    let eighth = b.capture();
    assert_eq!(eighth["pruned"], serde_json::json!([ids[0]]));
    b.repo.commit(&b.repo.source, "chore: ninth point");
    let ninth = b.capture();
    assert_eq!(ninth["pruned"], serde_json::json!([ids[1]]));

    assert_eq!(b.pairs("trash"), sorted(&ids[..2]));
    let mut kept = ids[2..].to_vec();
    kept.extend([&eighth, &ninth].map(|c| c["capture"].as_str().unwrap().to_owned()));
    assert_eq!(b.pairs("objects"), sorted(&kept));
}

#[test]
fn without_rolling_retention_the_eighth_capture_stops_uploads() {
    let b = BackupFixture::new();
    let ids = b.captures(8);
    assert_eq!(b.capture()["status"], "already-verified");
    b.repo.commit(&b.repo.source, "chore: one point too many");
    assert!(b.refused().contains("set rolling_retention"));
    assert_eq!(b.uploads(), 16);
    assert_eq!(b.pairs("objects"), sorted(&ids));
    assert!(b.pairs("trash").is_empty());
}

#[test]
fn enabling_rolling_retention_at_the_cap_captures_before_it_trashes() {
    let b = BackupFixture::new();
    let ids = b.captures(8);
    b.roll();
    let head = b.repo.commit(&b.repo.source, "chore: first rolling point");
    let fresh = b.capture();
    assert_eq!(fresh["status"], "captured");
    assert_eq!(fresh["refs"]["refs/heads/main"], head);
    assert_eq!(fresh["pruned"], serde_json::json!(ids[..2]));
    assert_eq!(b.pairs("objects").len(), 7);
}

#[test]
fn an_unchanged_tip_still_trashes_a_capture_beyond_the_seven_newest() {
    let b = BackupFixture::new();
    let ids = b.captures(8);
    b.roll();
    let current = b.capture();
    assert_eq!(current["status"], "already-verified");
    assert_eq!(current["pruned"], serde_json::json!([ids[0]]));
}

#[test]
fn nothing_is_trashed_when_the_newest_capture_does_not_verify() {
    let b = BackupFixture::new();
    let ids = b.captures(8);
    b.roll();

    // An unchanged tip rereads the newest stored payload.
    let newest = b.directory.join(format!("objects/{}.bundle", ids[7]));
    let intact = fs::read(&newest).unwrap();
    let mut damaged = intact.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&newest, damaged).unwrap();
    assert!(b.refused().contains("payload digest mismatch"));
    assert!(b.pairs("trash").is_empty());
    fs::write(&newest, intact).unwrap();

    // A new tip rereads the payload it has just uploaded.
    b.repo.commit(&b.repo.source, "chore: damaged upload");
    fs::write(b.directory.join("corrupt-upload"), "").unwrap();
    assert!(b.refused().contains("payload digest mismatch"));
    assert_eq!(fs::read_dir(b.directory.join("trash")).unwrap().count(), 0);
}

#[test]
fn a_future_dated_capture_stops_the_run_before_it_uploads() {
    use sha2::{Digest, Sha256};

    let b = BackupFixture::new();
    b.roll();
    let ids = b.captures(7);
    let remote = b.directory.join(format!("objects/{}.json", ids[6]));
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&remote).unwrap()).unwrap();
    manifest["captured_at"] = "2999-01-01T00:00:00Z".into();
    let bytes = serde_json::to_vec(&manifest).unwrap();
    fs::write(&remote, &bytes).unwrap();
    let ledger = b.repo.state.join("custody.json");
    let mut custody: serde_json::Value =
        serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
    custody["verified"][&ids[6]] = format!("{:x}", Sha256::digest(&bytes)).into();
    fs::write(&ledger, serde_json::to_vec(&custody).unwrap()).unwrap();

    b.repo
        .commit(&b.repo.source, "chore: after the clock moved back");
    let refused = b.refused();
    assert!(refused.contains(&ids[6]) && refused.contains("2999-01-01"));
    assert_eq!(b.uploads(), 14);
    assert_eq!(b.pairs("objects"), sorted(&ids));
    assert!(b.pairs("trash").is_empty());
    assert!(!b.repo.state.join("pending").exists());
}

#[test]
fn trashed_bytes_stay_charged_until_drive_drops_both_objects() {
    let b = BackupFixture::new();
    b.roll();
    b.captures(8);
    let trashed = b.pairs("trash")[0].clone();
    // Seven live captures fit with a new one, but not with the trashed one too.
    b.set_capacity(b.charged("objects") + b.charged("trash"));
    b.repo.commit(&b.repo.source, "chore: waits for the trash");
    assert!(b.refused().contains("capacity ceiling"));
    let charge = |b: &BackupFixture| {
        let custody = fs::read(b.repo.state.join("custody.json")).unwrap();
        let custody: serde_json::Value = serde_json::from_slice(&custody).unwrap();
        custody["trashed"].get(&trashed).cloned()
    };

    fs::remove_file(b.directory.join(format!("trash/{trashed}.json"))).unwrap();
    assert!(b.refused().contains("capacity ceiling"));
    assert!(charge(&b).is_some());

    fs::remove_file(b.directory.join(format!("trash/{trashed}.bundle"))).unwrap();
    let config = fs::read_to_string(&b.config).unwrap();
    let room = format!("capacity_bytes = {}", b.charged("objects") * 2);
    let config: Vec<_> = config
        .lines()
        .map(|line| {
            if line.starts_with("capacity_bytes") {
                room.as_str()
            } else {
                line
            }
        })
        .collect();
    fs::write(&b.config, config.join("\n")).unwrap();
    assert_eq!(b.capture()["status"], "captured");
    assert!(charge(&b).is_none());
}

#[test]
fn a_live_name_in_trash_keeps_every_charge_and_backups_continue() {
    let b = BackupFixture::new();
    b.roll();
    let ids = b.captures(8);
    let trashed = |b: &BackupFixture| {
        let custody = fs::read(b.repo.state.join("custody.json")).unwrap();
        let custody: serde_json::Value = serde_json::from_slice(&custody).unwrap();
        custody["trashed"].as_object().unwrap().clone()
    };
    let before = trashed(&b);

    // An upload that was trashed and retried leaves its name in both places,
    // and so does a listing that ignores the trash filter.
    let name = format!("{}.bundle", ids[7]);
    fs::copy(
        b.directory.join("objects").join(&name),
        b.directory.join("trash").join(&name),
    )
    .unwrap();
    for extension in ["json", "bundle"] {
        fs::remove_file(b.directory.join(format!("trash/{}.{extension}", ids[0]))).unwrap();
    }
    let out = b.cmd("backup").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let warning = String::from_utf8(out.stderr).unwrap();
    assert!(warning.contains(&name), "{warning}");
    assert_eq!(trashed(&b), before);

    fs::remove_file(b.directory.join("trash").join(&name)).unwrap();
    b.capture();
    assert!(trashed(&b).is_empty());
}

#[test]
fn a_failed_retention_operation_preserves_backups_and_halts_uploads() {
    let b = BackupFixture::new();
    b.roll();
    b.captures(7);
    b.repo.commit(&b.repo.source, "chore: eighth point");
    fs::write(b.directory.join("deletion-refuses"), "").unwrap();
    assert!(b.refused().contains("trash named backup object"));
    fs::remove_file(b.directory.join("deletion-refuses")).unwrap();
    assert!(b.refused().contains("retention stopped during deletion"));
    assert_eq!(b.uploads(), 16);
    assert_eq!(b.pairs("objects").len(), 8);
}

#[test]
fn actual_local_crypt_round_trip_with_cold_config() {
    let b = BackupFixture::new();
    let home = b.repo.env.home.path();
    let rclone = |arguments: &[&str]| {
        std::process::Command::new("rclone")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home)
            .args(arguments)
            .output()
    };
    // The portable test job has no rclone dependency. A qualification host must
    // run this case with rclone installed and look for the ciphertext check below.
    let obscured = match rclone(&["obscure", "test fixture password; not a real credential"]) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("local crypt fixture unavailable: rclone is not installed");
            return;
        }
        other => other.unwrap(),
    };
    assert!(obscured.status.success(), "{obscured:?}");
    let cipher = home.join("encrypted");
    fs::create_dir(&cipher).unwrap();
    let crypt = home.join("fixture-rclone.conf");
    fs::write(
        &crypt,
        format!(
            "[crypt]\ntype = crypt\nremote = {}\npassword = {}\n",
            cipher.display(),
            String::from_utf8(obscured.stdout).unwrap().trim()
        ),
    )
    .unwrap();
    let setup = rclone(&[
        "--config",
        crypt.to_str().unwrap(),
        "mkdir",
        "crypt:records-backup",
    ])
    .unwrap();
    assert!(setup.status.success(), "{setup:?}");
    let config_text = fs::read_to_string(&b.config).unwrap().replace(
        b.directory.join("live-route").to_str().unwrap(),
        crypt.to_str().unwrap(),
    );
    fs::write(&b.config, config_text).unwrap();
    let backup = b
        .cmd("backup")
        .env("FIXTURE_BACKUP_ACTUAL_CRYPT", "1")
        .output()
        .unwrap();
    assert!(backup.status.success(), "{backup:?}");
    let snapshot: serde_json::Value = serde_json::from_slice(&backup.stdout).unwrap();
    let container = fs::read_dir(&cipher).unwrap().next().unwrap().unwrap();
    let files: Vec<_> = fs::read_dir(container.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 2);
    for path in files {
        assert!(
            !path
                .to_string_lossy()
                .contains(snapshot["capture"].as_str().unwrap())
        );
        let raw = fs::read(path).unwrap();
        assert_eq!(&raw[..8], b"RCLONE\0\0");
    }

    let config = home.join("restore-only.toml");
    fs::write(
        &config,
        format!("remote = 'crypt:records-backup'\nquota_remote = 'drive'\nrclone_config = {:?}\ncapacity_bytes = 2000000\n", crypt.to_str().unwrap()),
    )
    .unwrap();
    let target = home.join("cold-crypt");
    let revision = b.repo.tip(&b.repo.source);
    fs::remove_dir_all(&b.repo.source).unwrap();
    fs::remove_dir_all(&b.repo.remote).unwrap();
    fs::remove_dir_all(&b.repo.state).unwrap();
    let restore = b
        .repo
        .env
        .raw(home)
        .env("FIXTURE_BACKUP_REMOTE", &b.directory)
        .env("FIXTURE_BACKUP_ACTUAL_CRYPT", "1")
        .args(["records", "restore", "--config"])
        .arg(config)
        .args([
            "--capture",
            snapshot["capture"].as_str().unwrap(),
            "--destination",
        ])
        .arg(&target)
        .output()
        .unwrap();
    assert!(restore.status.success(), "{restore:?}");
    git_fixture::assert_repo(home, &target);
    assert_eq!(b.repo.tip(&target), revision);
    eprintln!("local crypt fixture verified both ciphertext objects and a cold restore");
}

#[test]
fn a_pending_capture_refuses_a_revoked_private_pin() {
    use std::io::Write;

    let b = BackupFixture::new();
    let pin = b.repo.tip(&b.repo.source);
    b.repo.git(&b.repo.source, &["tag", "revoked"]);
    let original = fs::read(&b.config).unwrap();
    let mut config = fs::OpenOptions::new().append(true).open(&b.config).unwrap();
    writeln!(config, "[refs]\n\"refs/tags/revoked\" = {pin:?}").unwrap();
    fs::write(b.directory.join("quota"), "1\n").unwrap();
    assert_eq!(b.cmd("backup").output().unwrap().status.code(), Some(1));
    assert_eq!(b.uploads(), 0);
    fs::write(&b.config, original).unwrap();
    fs::write(b.directory.join("quota"), "2000000\n").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(common::err_detail(&refused).contains("approved durable refs changed"));
    assert_eq!(b.uploads(), 0);
    assert!(b.repo.state.join("pending/bundle").is_file());
}

#[test]
fn binding_quota_upload_and_readback_keep_one_rclone_config() {
    let b = BackupFixture::new();
    let config = b.directory.join("live-route");
    fs::write(&config, "drive").unwrap();
    fs::write(b.directory.join("route-switch"), "").unwrap();
    let output = b
        .cmd("backup")
        .env("RCLONE_CONFIG", &config)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(config).unwrap(), "other");
    assert_eq!(
        fs::read_dir(b.directory.join("objects")).unwrap().count(),
        2
    );
    assert!(!b.directory.join("other-objects").exists());
}

#[test]
fn a_prior_restore_ignores_unrelated_partial_and_duplicate_objects() {
    let b = BackupFixture::new();
    let snapshot = b.capture();
    let stray = format!("{}.bundle", "0".repeat(32));
    fs::write(b.directory.join("objects").join(&stray), "").unwrap();
    fs::write(b.directory.join("duplicate-name"), stray).unwrap();
    let restore = b.repo.env.home.path().join("unrelated-strays");
    let output = b
        .cmd("restore")
        .args([
            "--capture",
            snapshot["capture"].as_str().unwrap(),
            "--destination",
        ])
        .arg(&restore)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let backup = b.cmd("backup").output().unwrap();
    assert_eq!(backup.status.code(), Some(1), "{backup:?}");

    let capture = snapshot["capture"].as_str().unwrap();
    fs::write(
        b.directory.join("duplicate-name"),
        format!("{capture}.json"),
    )
    .unwrap();
    let rejected = b.repo.env.home.path().join("ambiguous-restore");
    let output = b
        .cmd("restore")
        .args(["--capture", capture, "--destination"])
        .arg(&rejected)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(common::err_detail(&output).contains("duplicate backup object"));
    assert!(!rejected.exists());
}

struct RouteFixture {
    code: Publisher,
    policy: PathBuf,
    enrollment: PathBuf,
    old: PathBuf,
}

impl RouteFixture {
    fn new() -> Self {
        let code = Publisher::new();
        let home = code.env.home.path();
        let old = home.join("former-records");
        let config = home.join(".config/tasks");
        fs::create_dir_all(&config).unwrap();
        let policy = config.join("records-route.toml");
        let enrollment = config.join("records-route.enrolled");
        let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
        fs::write(
            &policy,
            format!(
                "version = 1\nhost = {:?}\nauthority_host = 'records-authority-fixture'\nretired_roots = [{old:?}]\n[projects.moved]\ncheckout = {:?}\ncommon_git_dir = {:?}\naliases = ['stale']\n",
                host.trim(), code.source, code.source.join(".git"),
            ),
        )
        .unwrap();
        fs::write(&enrollment, "1\n").unwrap();
        Self {
            code,
            policy,
            enrollment,
            old,
        }
    }

    fn denied(output: std::process::Output) {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "records_on_titan", "{output:?}");
        assert!(
            error["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("Records are on Titan"),
            "{output:?}"
        );
    }
}

#[test]
fn route_enrolled_where_refuses_moved_worktrees_even_without_registration() {
    let route = RouteFixture::new();
    let linked = route.code.env.home.path().join("linked");
    route.code.git(
        &route.code.source,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "fixture-linked",
            linked.to_str().unwrap(),
        ],
    );
    assert_eq!(
        Path::new(&route.code.git(&linked, &["rev-parse", "--show-toplevel"])),
        linked
    );
    assert!(
        Path::new(
            &route
                .code
                .git(&linked, &["rev-parse", "--absolute-git-dir"])
        )
        .starts_with(route.code.source.join(".git/worktrees"))
    );
    for checkout in [&route.code.source, &linked] {
        RouteFixture::denied(route.code.env.raw(checkout).arg("where").output().unwrap());
    }
    let independent = route.code.env.home.path().join("independent");
    fs::create_dir(&independent).unwrap();
    let independent_config = independent.join("tasks");
    fs::create_dir(&independent_config).unwrap();
    fs::write(
        independent_config.join(".config.toml"),
        "prefix = 'local'\nstage = 'experimental'\n",
    )
    .unwrap();
    let allowed = route
        .code
        .env
        .raw(&independent)
        .arg("where")
        .output()
        .unwrap();
    assert!(allowed.status.success(), "{allowed:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&allowed.stdout).unwrap();
    assert_eq!(receipt["project"]["prefix"], "local");
}

/// `tasks resolve` output for one input, which must succeed.
fn resolve_row(env: &TestEnv, dir: &Path, input: &str) -> serde_json::Value {
    env.json(dir, &["resolve", input])["results"][0].clone()
}

#[test]
fn route_resolve_names_the_moved_checkout() {
    let mut route = RouteFixture::new();
    let local = route.code.env.init("local");
    let env = &route.code.env;
    let source = route.code.source.canonicalize().unwrap();
    for dir in [env.home.path(), &source] {
        for input in ["moved", "stale"] {
            let piped: serde_json::Value = serde_json::from_slice(
                &env.cmd(dir)
                    .args(["resolve", "--stdin"])
                    .write_stdin(format!("{input}\n"))
                    .assert()
                    .success()
                    .get_output()
                    .stdout,
            )
            .unwrap();
            for row in [resolve_row(env, dir, input), piped["results"][0].clone()] {
                assert_eq!(
                    row,
                    serde_json::json!({
                        "input": input, "kind": "prefix", "status": "unregistered",
                        "prefix": input, "checkout": source,
                        "routed": {"prefix": "moved", "records_host": "records-authority-fixture"},
                    })
                );
            }
        }
    }
    let row = resolve_row(env, &source, "local");
    assert_eq!(row["checkout"], local.to_str().unwrap(), "{row}");
    for input in ["unknown", "moved-0123ab", source.to_str().unwrap()] {
        let row = resolve_row(env, env.home.path(), input);
        assert_eq!(row["status"], "unregistered", "{row}");
        assert!(row.get("checkout").is_none(), "{row}");
        assert!(row.get("routed").is_none(), "{row}");
    }
    RouteFixture::denied(env.raw(&source).arg("projects").output().unwrap());

    let all = env.json(env.home.path(), &["resolve", "--all"]);
    let policy = fs::read_to_string(&route.policy).unwrap();
    let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    fs::write(
        &route.policy,
        policy.replace("records-authority-fixture", host.trim()),
    )
    .unwrap();
    let row = resolve_row(env, env.home.path(), "moved");
    assert_eq!(
        row,
        serde_json::json!({
            "input": "moved", "kind": "prefix", "status": "unregistered", "prefix": "moved",
        })
    );
    fs::remove_file(&route.policy).unwrap();
    fs::remove_file(&route.enrollment).unwrap();
    assert_eq!(all, env.json(env.home.path(), &["resolve", "--all"]));
}

#[test]
fn route_resolve_gives_a_stale_registration_no_path() {
    let route = RouteFixture::new();
    let env = &route.code.env;
    let registry = env.home.path().join(".config/tasks/projects.toml");
    for root in [route.code.source.clone(), env.home.path().join("absent")] {
        fs::write(&registry, format!("[projects]\nmoved = {root:?}\n")).unwrap();
        let row = resolve_row(env, env.home.path(), "moved");
        assert_eq!(row["status"], "resolved", "{row}");
        for field in ["checkout", "missing", "routed", "entry"] {
            assert!(row.get(field).is_none(), "{field}: {row}");
        }
        let error = row["entry_error"].as_str().unwrap();
        assert!(error.contains("records-authority-fixture"), "{error}");
        assert!(error.contains("`tasks unregister moved`"), "{error}");
    }
    env.json(env.home.path(), &["unregister", "moved"]);
    let row = resolve_row(env, env.home.path(), "moved");
    assert_eq!(row["routed"]["prefix"], "moved", "{row}");

    fs::write(
        &registry,
        format!("[projects]\nother = {:?}\n", route.old.join("other")),
    )
    .unwrap();
    let row = resolve_row(env, env.home.path(), "other");
    let error = row["entry_error"].as_str().unwrap();
    assert!(error.contains("retired records root"), "{error}");
    assert!(row.get("checkout").is_none(), "{row}");
    assert!(row.get("missing").is_none(), "{row}");
}

/// Spellings of a directory that lie in, link into, or pass through the retired root.
fn retired_spellings(route: &RouteFixture) -> [PathBuf; 3] {
    let home = route.code.env.home.path();
    let inside = route.old.join("code");
    fs::create_dir_all(&inside).unwrap();
    let link = home.join("into-retired");
    std::os::unix::fs::symlink(&inside, &link).unwrap();
    let elsewhere = home.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let through = route.old.join("out");
    std::os::unix::fs::symlink(&elsewhere, &through).unwrap();
    [inside, link, through]
}

#[test]
fn route_refuses_a_moved_checkout_in_a_retired_root() {
    let route = RouteFixture::new();
    let env = &route.code.env;
    let policy = fs::read_to_string(&route.policy).unwrap();
    let source = format!("checkout = {:?}", route.code.source);
    assert!(policy.contains(&source));
    for checkout in retired_spellings(&route) {
        fs::write(
            &route.policy,
            policy.replace(&source, &format!("checkout = {checkout:?}")),
        )
        .unwrap();
        for args in [["resolve", "moved"], ["projects", "--paths"]] {
            let out = env.raw(env.home.path()).args(args).output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(error["error"]["kind"], "config", "{error}");
            let detail = error["error"]["detail"].as_str().unwrap();
            assert!(detail.contains("\"moved\""), "{detail}");
            assert!(detail.contains("retired root"), "{detail}");
        }
    }
}

#[test]
fn route_resolve_withholds_a_project_checkout_in_a_retired_root() {
    let mut route = RouteFixture::new();
    let local = route.code.env.init("local");
    let spellings = retired_spellings(&route);
    let env = &route.code.env;
    let home = env.home.path();
    let (code, overlay) = (home.join("linked-code"), home.join("overlay"));
    for dir in [&code, &overlay] {
        fs::create_dir(dir).unwrap();
    }
    route.code.git(&code, &["init", "-q"]);
    env.json(
        &overlay,
        &[
            "init",
            "--prefix",
            "lnk",
            "--checkout",
            code.to_str().unwrap(),
        ],
    );
    assert_eq!(
        resolve_row(env, home, "lnk")["checkout"],
        code.canonicalize().unwrap().to_str().unwrap()
    );
    let config = overlay.join("tasks/.config.toml");
    for checkout in &spellings {
        fs::write(
            &config,
            format!("prefix = \"lnk\"\n[checkout]\npath = {checkout:?}\n"),
        )
        .unwrap();
        let out = env.json(home, &["resolve", "lnk", "local"]);
        let [row, other] = out["results"].as_array().unwrap().as_slice() else {
            panic!("{out}");
        };
        assert!(row["entry_error"].is_string(), "{row}");
        for field in ["checkout", "missing", "entry"] {
            assert!(row.get(field).is_none(), "{field}: {row}");
        }
        assert_eq!(other["checkout"], local.to_str().unwrap(), "{other}");
        env.json(&local, &["list"]);
    }

    // A paired project whose records are gone answers with its registered root.
    let registry = home.join(".config/tasks/projects.toml");
    for checkout in &spellings {
        fs::write(
            &registry,
            format!(
                "[projects]\npaired = {checkout:?}\n[records]\npaired = {:?}\n",
                home.join("store/paired")
            ),
        )
        .unwrap();
        let row = resolve_row(env, home, "paired");
        assert!(row["entry_error"].is_string(), "{row}");
        assert!(row.get("checkout").is_none(), "{row}");
        assert!(row.get("missing").is_none(), "{row}");
    }
}

#[test]
fn route_existing_tt_refuses_before_launch_with_a_checkout_policy() {
    let route = RouteFixture::new();
    fs::write(
        route.code.source.join(".tt.toml"),
        "automatic_broad = false\nbroad_targets = ['test']\n",
    )
    .unwrap();
    let task = assert_cmd::cargo::cargo_bin("tasks");
    std::os::unix::fs::symlink(task, route.code.env.fake_bin().join("tasks")).unwrap();
    let canary = route.code.env.home.path().join("test-launched");
    let out = std::process::Command::new("python3")
        .env_clear()
        .envs(common::isolated_env(route.code.env.home.path()))
        .current_dir(&route.code.source)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tt"))
        .args(["test-one", "--", "touch"])
        .arg(&canary)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("records_on_titan"),
        "{out:?}"
    );
    assert!(!canary.exists());
}

#[test]
fn route_explicit_maintenance_refuses_retired_destination_via_alias() {
    let route = RouteFixture::new();
    fs::create_dir(&route.old).unwrap();
    let alias = route.code.env.home.path().join("old-alias");
    std::os::unix::fs::symlink(&route.old, &alias).unwrap();
    let out = route
        .code
        .env
        .raw(route.code.env.home.path())
        .args(["records", "route", "--config"])
        .arg(&route.policy)
        .args(["--operation", "maintenance", "--destination"])
        .arg(alias)
        .output()
        .unwrap();
    RouteFixture::denied(out);

    let local = route.code.env.home.path().join("former-records-other");
    fs::create_dir(&local).unwrap();
    let out = route
        .code
        .env
        .raw(route.code.env.home.path())
        .args(["records", "route", "--config"])
        .arg(&route.policy)
        .args(["--operation", "maintenance", "--destination"])
        .arg(local)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["status"], "local");
}

#[test]
fn route_reappeared_retired_path_cannot_claim_an_independent_store() {
    let mut route = RouteFixture::new();
    let independent = route.code.env.init("local");
    std::os::unix::fs::symlink(&independent, &route.old).unwrap();
    RouteFixture::denied(
        route
            .code
            .env
            .raw(&independent)
            .arg("where")
            .arg(&route.old)
            .output()
            .unwrap(),
    );
    let result = route
        .code
        .env
        .raw(&independent)
        .arg("where")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let result: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(result["project"]["prefix"], "local");
}

#[test]
fn route_refuses_a_retired_path_under_an_aliased_parent_before_init() {
    let route = RouteFixture::new();
    let home = route.code.env.home.path();
    let revived = home.join("revived-target");
    fs::create_dir(&revived).unwrap();
    std::os::unix::fs::symlink(&revived, &route.old).unwrap();
    let alias = home.join("synced-alias");
    std::os::unix::fs::symlink(home, &alias).unwrap();
    let destination = alias.join(route.old.file_name().unwrap());
    RouteFixture::denied(
        route
            .code
            .env
            .raw(home)
            .args(["records", "route", "--config"])
            .arg(&route.policy)
            .args(["--operation", "maintenance", "--destination"])
            .arg(&destination)
            .output()
            .unwrap(),
    );
    RouteFixture::denied(
        route
            .code
            .env
            .raw(home)
            .args(["init", "--prefix", "local", "--records"])
            .arg(&destination)
            .output()
            .unwrap(),
    );
    assert!(fs::read_dir(&revived).unwrap().next().is_none());
    assert!(!home.join(".config/tasks/projects.toml").exists());
}

#[test]
fn route_refuses_a_symlink_chain_through_a_revived_retired_root() {
    let route = RouteFixture::new();
    let home = route.code.env.home.path();
    let revived = home.join("revived-target");
    fs::create_dir(&revived).unwrap();
    std::os::unix::fs::symlink(&revived, &route.old).unwrap();
    let alias = home.join("old-alias");
    std::os::unix::fs::symlink(route.old.file_name().unwrap(), &alias).unwrap();

    RouteFixture::denied(
        route
            .code
            .env
            .raw(home)
            .args(["records", "route", "--config"])
            .arg(&route.policy)
            .args(["--operation", "maintenance", "--destination"])
            .arg(&alias)
            .output()
            .unwrap(),
    );
    RouteFixture::denied(
        route
            .code
            .env
            .raw(home)
            .args(["init", "--prefix", "local", "--records"])
            .arg(&alias)
            .output()
            .unwrap(),
    );
    assert!(fs::read_dir(&revived).unwrap().next().is_none());
    assert!(!home.join(".config/tasks/projects.toml").exists());

    let independent = home.join("independent-alias");
    std::os::unix::fs::symlink(&revived, &independent).unwrap();
    let admitted = home.join("admitted-alias");
    std::os::unix::fs::symlink(&independent, &admitted).unwrap();
    let out = route
        .code
        .env
        .raw(home)
        .args(["records", "route", "--config"])
        .arg(&route.policy)
        .args(["--operation", "maintenance", "--destination"])
        .arg(admitted)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn route_refuses_a_dangling_alias_to_an_absent_retired_parent() {
    let route = RouteFixture::new();
    let home = route.code.env.home.path();
    let parent = home.join("absent-parent");
    let retired = parent.join("records");
    let policy = fs::read_to_string(&route.policy)
        .unwrap()
        .replace(&format!("{:?}", route.old), &format!("{retired:?}"));
    assert!(policy.contains(&format!("{retired:?}")));
    fs::write(&route.policy, policy).unwrap();
    let alias = home.join("dangling-parent");
    std::os::unix::fs::symlink(&parent, &alias).unwrap();
    let chained = home.join("dangling-chain");
    std::os::unix::fs::symlink(&alias, &chained).unwrap();

    for destination in [alias.join("records"), chained.join("records/sub")] {
        RouteFixture::denied(
            route
                .code
                .env
                .raw(home)
                .args(["records", "route", "--config"])
                .arg(&route.policy)
                .args(["--operation", "maintenance", "--destination"])
                .arg(&destination)
                .output()
                .unwrap(),
        );
    }
    assert!(!parent.exists());
    assert!(!home.join(".config/tasks/projects.toml").exists());

    let unrelated = home.join("dangling-elsewhere");
    std::os::unix::fs::symlink(home.join("absent-other"), &unrelated).unwrap();
    let out = route
        .code
        .env
        .raw(home)
        .args(["records", "route", "--config"])
        .arg(&route.policy)
        .args(["--operation", "maintenance", "--destination"])
        .arg(unrelated.join("records"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn route_rejects_a_retired_root_under_a_dangling_parent() {
    let route = RouteFixture::new();
    let home = route.code.env.home.path();
    let alias = home.join("retired-alias");
    let absent = home.join("absent-parent");
    std::os::unix::fs::symlink(&absent, &alias).unwrap();
    let retired = alias.join("records");
    let policy = fs::read_to_string(&route.policy)
        .unwrap()
        .replace(&format!("{:?}", route.old), &format!("{retired:?}"));
    fs::write(&route.policy, policy).unwrap();
    let other_alias = home.join("other-alias");
    std::os::unix::fs::symlink(&absent, &other_alias).unwrap();

    let results = [
        route
            .code
            .env
            .raw(home)
            .args(["records", "route", "--config"])
            .arg(&route.policy)
            .args(["--operation", "maintenance", "--destination"])
            .arg(absent.join("records"))
            .output()
            .unwrap(),
        route
            .code
            .env
            .raw(home)
            .args(["init", "--prefix", "local", "--records"])
            .arg(other_alias.join("records"))
            .output()
            .unwrap(),
    ];
    assert_eq!(
        results.each_ref().map(|out| out.status.code()),
        [Some(1), Some(1)],
        "{results:?}"
    );
    for result in results {
        assert_eq!(common::err_kind(&result), "config");
        assert!(common::err_detail(&result).contains("dangling symlink"));
    }
    assert!(!absent.exists());
    assert!(!home.join(".config/tasks/projects.toml").exists());
}

#[test]
fn route_missing_descriptor_after_enrollment_does_not_publish() {
    let route = RouteFixture::new();
    fs::remove_file(&route.policy).unwrap();
    assert!(route.enrollment.is_file());
    let prior = route.code.tip(&route.code.remote);
    route
        .code
        .commit(&route.code.source, "chore: future records");
    let refused = route.code.command().output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(
        common::err_detail(&refused).contains("records-route.toml"),
        "{refused:?}"
    );
    assert_eq!(route.code.tip(&route.code.remote), prior);
    assert!(!route.code.state.join("push.json").exists());
}

#[test]
fn route_refuses_direct_ids_and_old_records_init_without_creating_state() {
    let route = RouteFixture::new();
    let independent = route.code.env.home.path().join("neutral");
    fs::create_dir(&independent).unwrap();
    for id in ["moved-123456", "stale-123456"] {
        RouteFixture::denied(
            route
                .code
                .env
                .raw(&independent)
                .args(["start", id])
                .output()
                .unwrap(),
        );
    }
    RouteFixture::denied(
        route
            .code
            .env
            .raw(&route.code.source)
            .args(["init", "--prefix", "moved", "--records"])
            .arg(&route.old)
            .output()
            .unwrap(),
    );
    assert!(!route.old.exists());
    let registry = route
        .code
        .env
        .home
        .path()
        .join(".config/tasks/projects.toml");
    assert!(!registry.exists());
}

#[test]
fn route_independent_checks_fail_only_when_they_require_moved_records() {
    let mut route = RouteFixture::new();
    let independent = route.code.env.init("local");
    let check = || {
        route
            .code
            .env
            .raw(&independent)
            .arg("check")
            .output()
            .unwrap()
    };
    let allowed = check();
    assert!(allowed.status.success(), "{allowed:?}");
    let task = route
        .code
        .env
        .cmd(&independent)
        .args(["add", "Check a cross-store dependency"])
        .output()
        .unwrap();
    assert!(task.status.success(), "{task:?}");
    let record: serde_json::Value = serde_json::from_slice(&task.stdout).unwrap();
    let id = record["id"].as_str().unwrap();
    let file = independent.join(format!("tasks/{id}.md"));
    let before = fs::read_to_string(&file).unwrap();
    assert!(before.contains("depends: []"));
    let required = before.replace("depends: []", "depends: [moved-123456]");
    fs::write(&file, &required).unwrap();
    RouteFixture::denied(check());
    assert_eq!(fs::read_to_string(&file).unwrap(), required);

    RouteFixture::denied(
        route
            .code
            .env
            .raw(&independent)
            .args(["search", "dependency", "--projects", "local,moved"])
            .output()
            .unwrap(),
    );
}
