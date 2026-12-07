//! Pin transport configuration and check the actual Git pre-push advertisement.

use crate::error::{Error, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) struct FrozenConfig(Vec<(String, String)>);

impl FrozenConfig {
    pub(super) fn capture(mut git: Command) -> Result<Self> {
        let config = super::push::read(
            git.args(["config", "--includes", "--show-scope", "--null", "--list"]),
            "freeze transport configuration",
        )?;
        let parts = config.split_terminator('\0').collect::<Vec<_>>();
        let (pairs, remainder) = parts.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(Error::Config(
                "records push: malformed Git config listing".into(),
            ));
        }
        let mut entries = Vec::new();
        for entry in pairs {
            // The stage's own checked, private config is stable under the publisher
            // lock. Flatten inherited configuration so includes cannot change it.
            if !matches!(entry[0], "system" | "global" | "command") {
                continue;
            }
            let (key, value) = entry[1].split_once('\n').unwrap_or((entry[1], "true"));
            if key.starts_with("include.") || key.starts_with("includeif.") {
                continue;
            }
            // Git prefers URL-scoped settings to a general command-line setting.
            if key.starts_with("http.") && key.ends_with(".followredirects") {
                continue;
            }
            entries.push((key.to_owned(), value.to_owned()));
        }
        Ok(Self(entries))
    }

    pub(super) fn apply(&self, cmd: &mut Command) {
        cmd.env_remove("GIT_CONFIG_PARAMETERS")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_COUNT", self.0.len().to_string());
        for (index, (key, value)) in self.0.iter().enumerate() {
            cmd.env(format!("GIT_CONFIG_KEY_{index}"), key)
                .env(format!("GIT_CONFIG_VALUE_{index}"), value);
        }
    }
}

pub(super) fn write_push_guard(stage: &Path) -> Result<PathBuf> {
    let dir = stage.join("records-push-hooks");
    fs::create_dir_all(&dir)?;
    let hook = dir.join("pre-push");
    // Preserve the source checkout's conventional hook after guarding the ref and
    // destination that Git is actually using. Configured hooks still run through Git.
    crate::repo::atomic_write(
        &hook,
        br#"#!/bin/sh
set -eu
[ "$2" = "$TASKS_RECORDS_EXPECTED_DESTINATION" ] || exit 1
if IFS= read -r update; then
    read -r local_ref new remote_ref old <<EOF_UPDATE
$update
EOF_UPDATE
    [ "$remote_ref" = refs/heads/main ] && [ "$old" = "$TASKS_RECORDS_EXPECTED_MAIN" ] || exit 1
    if IFS= read -r extra; then exit 1; fi
    if [ -x "$TASKS_RECORDS_SOURCE_PRE_PUSH" ]; then
        printf '%s\n' "$update" | "$TASKS_RECORDS_SOURCE_PRE_PUSH" "$@"
    fi
elif [ -x "$TASKS_RECORDS_SOURCE_PRE_PUSH" ]; then
    "$TASKS_RECORDS_SOURCE_PRE_PUSH" "$@" </dev/null
fi
"#,
    )?;
    fs::set_permissions(hook, fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}
