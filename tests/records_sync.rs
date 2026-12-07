//! Disposable repositories for the committed-records publication entry point.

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
