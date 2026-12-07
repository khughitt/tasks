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
    entries = [{"Name": p.name, "Size": p.stat().st_size} for p in objects.iterdir()]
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
        out.write(Path(source).read_bytes())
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
    target.unlink()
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

    fn uploads(&self) -> usize {
        fs::read_to_string(self.directory.join("uploads"))
            .map(|text| text.lines().count())
            .unwrap_or(0)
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

#[test]
fn retention_trashes_only_the_named_old_pair_and_keeps_charging_it() {
    let b = BackupFixture::new();
    let first = b.capture();
    let id = first["capture"].as_str().unwrap();
    for _ in 1..8 {
        b.repo.commit(&b.repo.source, "chore: new recovery point");
        b.capture();
    }
    let full = fs::read_dir(b.directory.join("objects"))
        .unwrap()
        .map(|entry| {
            let bytes = entry.unwrap().metadata().unwrap().len();
            bytes + 32 + 16 * bytes.div_ceil(65536)
        })
        .sum::<u64>();
    let initial = fs::read_to_string(&b.config).unwrap();
    let config = initial.replace(
        "capacity_bytes = 2000000",
        &format!("capacity_bytes = {full}"),
    );
    fs::write(&b.config, format!("{config}prune_capture = {id:?}\n")).unwrap();
    assert_eq!(b.capture()["pruned"], id);
    assert_eq!(
        fs::read_to_string(b.directory.join("pruned")).unwrap(),
        format!("{id}.json\n{id}.bundle\n")
    );

    b.repo.commit(
        &b.repo.source,
        "chore: another point would exceed charged capacity",
    );
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(common::err_detail(&refused).contains("charged trash"));
    assert_eq!(b.uploads(), 16);
    assert_eq!(
        fs::read_dir(b.directory.join("objects")).unwrap().count(),
        14
    );
}

#[test]
fn a_failed_retention_operation_preserves_backups_and_halts_uploads() {
    let b = BackupFixture::new();
    let first = b.capture();
    let id = first["capture"].as_str().unwrap();
    for _ in 1..8 {
        b.repo.commit(&b.repo.source, "chore: new recovery point");
        b.capture();
    }
    let mut config = fs::OpenOptions::new().append(true).open(&b.config).unwrap();
    use std::io::Write;
    writeln!(config, "prune_capture = {id:?}").unwrap();
    fs::write(b.directory.join("deletion-refuses"), "").unwrap();
    let refused = b.cmd("backup").output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let blocked = b.cmd("backup").output().unwrap();
    assert!(common::err_detail(&blocked).contains("retention stopped during deletion"));
    assert_eq!(b.uploads(), 16);
    assert_eq!(
        fs::read_dir(b.directory.join("objects")).unwrap().count(),
        16
    );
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

#[test]
fn eligible_catchup_prune_proceeds_to_capture_the_new_tip() {
    use std::io::Write;

    let b = BackupFixture::new();
    let first = b.capture();
    for _ in 1..8 {
        b.repo
            .commit(&b.repo.source, "chore: recent recovery point");
        b.capture();
    }
    let head = b
        .repo
        .commit(&b.repo.source, "chore: records after the old backup");
    let id = first["capture"].as_str().unwrap();
    let mut config = fs::OpenOptions::new().append(true).open(&b.config).unwrap();
    writeln!(config, "prune_capture = {id:?}").unwrap();
    let fresh = b.capture();
    assert_eq!(fresh["status"], "captured");
    assert_eq!(fresh["refs"]["refs/heads/main"], head);
    assert_eq!(fresh["pruned"], id);
    assert_eq!(b.uploads(), 18);
}
