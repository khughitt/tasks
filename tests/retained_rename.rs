mod common;
use common::{
    git,
    retained::{RetainedEnv, checkpoint, checkpoint_request, declaration},
};
use serde_json::json;

// Simulate a reviewed cutover before the command's preservation route is enabled.
fn seed_rename(f: &mut RetainedEnv, target: &str) -> (String, String) {
    let old_id = f.id.clone();
    let old_prefix = old_id.split('-').next().unwrap().to_string();
    let commit = f.basis();
    let basis = f.state()["basis"].clone();
    let from_subdir = basis["records_subdir"].as_str().unwrap();
    let config = f.records.join("tasks/.config.toml");
    let mut value: toml::Value =
        toml::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let detached = basis["layout"] == "detached";
    let to_subdir = if detached { target } else { from_subdir };
    let edge = json!({"version":1,"from_prefix":old_prefix,"to_prefix":target,"layout":basis["layout"],"from_subdir":from_subdir,"to_subdir":to_subdir,"commit":commit,"retained_ref":"refs/heads/main"});
    let table = value.as_table_mut().unwrap();
    table
        .entry("retention_lineage")
        .or_insert(toml::Value::Array(vec![]))
        .as_array_mut()
        .unwrap()
        .push(toml::Value::try_from(edge).unwrap());
    table.insert("prefix".into(), toml::Value::String(target.into()));
    std::fs::write(&config, toml::to_string(&value).unwrap()).unwrap();
    let paths: Vec<_> = std::fs::read_dir(f.records.join("tasks"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "md"))
        .collect();
    for path in paths {
        let old = path.file_stem().unwrap().to_str().unwrap();
        let new = format!("{target}-{}", old.split_once('-').unwrap().1);
        let raw = std::fs::read_to_string(&path).unwrap().replacen(
            &format!("id: {old}\n"),
            &format!("id: {new}\n"),
            1,
        );
        std::fs::write(path.with_file_name(format!("{new}.md")), raw).unwrap();
        std::fs::remove_file(&path).unwrap();
        let files = f.records.join(format!("tasks/files/{old}"));
        if files.exists() {
            std::fs::rename(&files, files.with_file_name(&new)).unwrap();
        }
    }
    let git_root = if detached {
        f.records.parent().unwrap().to_path_buf()
    } else {
        f.records.clone()
    };
    if detached {
        let dest = f.records.with_file_name(target);
        std::fs::rename(&f.records, &dest).unwrap();
        f.records = dest;
    }
    git(&git_root, &["add", "-A"]);
    git(&git_root, &["commit", "-qm", "fixture rename"]);
    let registry = f.env.home.path().join(".config/tasks/projects.toml");
    let mut v: toml::Value = toml::from_str(&std::fs::read_to_string(&registry).unwrap()).unwrap();
    for key in ["projects", "records"] {
        if let Some(t) = v.get_mut(key).and_then(|v| v.as_table_mut())
            && let Some(old) = t.remove(&old_prefix)
        {
            t.insert(
                target.into(),
                if key == "records" {
                    toml::Value::String(f.records.to_str().unwrap().into())
                } else {
                    old
                },
            );
        }
    }
    if let Some(aliases) = v.get_mut("aliases").and_then(|v| v.as_table_mut()) {
        for (_, value) in aliases.iter_mut() {
            if value.as_str() == Some(old_prefix.as_str()) {
                *value = toml::Value::String(target.into());
            }
        }
    }
    v.as_table_mut()
        .unwrap()
        .entry("aliases")
        .or_insert(toml::Value::Table(Default::default()))
        .as_table_mut()
        .unwrap()
        .insert(old_prefix, toml::Value::String(target.into()));
    std::fs::write(registry, toml::to_string(&v).unwrap()).unwrap();
    f.id = format!("{target}-{}", old_id.split_once('-').unwrap().1);
    (old_id, commit)
}
fn observed(layout: &str) -> RetainedEnv {
    let f = RetainedEnv::new(layout);
    let payload = f.dir.join("payload");
    std::fs::write(&payload, "original").unwrap();
    common::retained::seed_historical_operation(
        &f,
        common::retained::HistoricalScenario::CheckpointCompleted,
    );
    f.json(&["park", &f.id, "rename fixture"]);
    f
}
#[test]
fn retention_rename_lineage_reads() {
    for layout in ["in-tree", "detached", "linked"] {
        let mut f = observed(layout);
        let before = f.state();
        let envelopes = before["operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["note"].clone())
            .collect::<Vec<_>>();
        let (old, commit) = seed_rename(&mut f, "new");
        let current = f.state();
        assert_eq!(current["complete"], true, "{current}");
        assert_eq!(current["task"], f.id);
        assert_eq!(
            current["operations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["note"].clone())
                .collect::<Vec<_>>(),
            envelopes
        );
        let historical = f.json(&["retained", "state", &f.id, "--at", &commit]);
        assert_eq!(historical["task"], old);
        assert_eq!(historical["basis"]["commit"], commit);
        assert_eq!(
            historical["basis"]["task_path"],
            before["basis"]["task_path"]
        );
        seed_rename(&mut f, "third");
        assert_eq!(f.state()["complete"], true);
    }
}
#[test]
fn retention_rename_lineage_rejects() {
    for field in ["commit", "retained_ref", "from_subdir", "layout", "version"] {
        let mut f = observed("in-tree");
        seed_rename(&mut f, "new");
        let p = f.records.join("tasks/.config.toml");
        let mut v: toml::Value = toml::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        v["retention_lineage"][0][field] = match field {
            "commit" => toml::Value::String("0".repeat(40)),
            "version" => toml::Value::Integer(2),
            "layout" => toml::Value::String("detached".into()),
            _ => toml::Value::String("missing".into()),
        };
        std::fs::write(p, toml::to_string(&v).unwrap()).unwrap();
        let out = f.cmd().args(["retained", "state", &f.id]).output().unwrap();
        assert!(!out.status.success(), "accepted bad {field}: {out:?}");
    }
}
#[test]
fn retention_rename_lineage_publications() {
    let mut f = observed("in-tree");
    let before = f.state();
    seed_rename(&mut f, "new");
    let after = f.state();
    assert_eq!(after["complete"], true);
    for (a, b) in after["operations"]
        .as_array()
        .unwrap()
        .iter()
        .zip(before["operations"].as_array().unwrap())
    {
        assert_eq!(a["note"], b["note"]);
    }
    // A missing original artifact must not be replaced by the live moved file.
    let op = before["operations"][0]["note"]["request"]["name"]
        .as_str()
        .unwrap();
    let path = f.records.join(format!("tasks/files/{}/{op}", f.id));
    std::fs::write(path, b"corrupt live copy").unwrap();
    assert_eq!(f.state()["complete"], true);
}

#[test]
fn retention_rename_lineage_reads_archives() {
    let mut f = RetainedEnv::new("in-tree");
    for i in 0..4 {
        let mut r = f.record();
        r["purpose"] = json!(format!("Review {i}"));
        f.note(r);
    }
    let preview = f.json(&["archive-notes", &f.id]);
    f.json(&[
        "archive-notes",
        &f.id,
        "--expect",
        preview["source_sha256"].as_str().unwrap(),
    ]);
    let before = f.state();
    let (_, commit) = seed_rename(&mut f, "new");
    assert_eq!(
        f.state()["items"][0]["record"],
        before["items"][0]["record"]
    );
    assert_eq!(
        f.json(&["retained", "state", &f.id, "--at", &commit])["items"][0]["source"]["ordinal"],
        before["items"][0]["source"]["ordinal"]
    );
}

#[test]
fn retention_rename_lineage_reconciled() {
    use common::retained::{host, transfer_fixture, transfer_request};
    let (mut f, to, file) = transfer_fixture();
    let request = transfer_request(&f, &to);
    let path = f.request("transfer.json", &request);
    let out = f
        .cmd()
        .env("TASKS_RETAINED_STOP_AFTER", "receiver_published")
        .args([
            "retained",
            "transfer",
            &f.id,
            &to,
            "--request",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(86));
    std::fs::remove_file(file).unwrap();
    let request = json!({"version":1,"operation":{"coordinator":f.id,"operation_id":"a".repeat(32)},"reconciliation_id":"c".repeat(32),"inputs":[{"task":f.id,"basis":f.state()["basis"]},{"task":to,"basis":f.json(&["retained","state",&to])["basis"]}],"reason":"Keep both custodies"});
    let path = f.request("reconcile.json", &request);
    f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    f.json(&["park", &f.id, "rename"]);
    f.json(&["park", &to, "rename"]);
    seed_rename(&mut f, "new");
    assert_eq!(f.state()["complete"], true);
    let receiver = format!("new-{}", to.split_once('-').unwrap().1);
    assert_eq!(f.json(&["retained", "state", &receiver])["complete"], true);
    let _ = host();
}

#[test]
fn retention_rename_operations_custody() {
    use common::retained::{transfer, transfer_request};
    let mut f = observed("detached");
    let old = f.id.clone();
    seed_rename(&mut f, "new");
    assert_eq!(
        f.state()["items"][0]["record"]["next_owner"],
        format!("task:{old}")
    );
    let to = f.json(&["add", "Receiver"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    f.json(&["start", &f.id]);
    f.json(&["start", &to]);
    let request = transfer_request(&f, &to);
    let result = transfer(&f, &to, &request);
    assert_eq!(result["outcome"], "transferred");
    assert_eq!(f.state()["items"][0]["record"]["state"], "released");
}
#[test]
fn retention_rename_operations_manifest() {
    for layout in ["detached", "linked"] {
        let mut f = RetainedEnv::new(layout);
        f.json(&["start", &f.id]);
        let a = f.dir.join("scratch");
        let b = f.dir.join("evidence");
        for d in [&a, &b] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("member"), "exact").unwrap();
        }
        checkpoint(
            &f,
            &checkpoint_request(
                &f,
                1,
                json!([declaration(&a, "scratch"), declaration(&b, "evidence")]),
            ),
        );
        f.json(&["park", &f.id, "rename"]);
        let before = f.state();
        let old_path =
            std::path::PathBuf::from(before["items"][0]["record"]["manifest"].as_str().unwrap());
        let bytes = std::fs::read(&old_path).unwrap();
        seed_rename(&mut f, "new");
        assert!(!old_path.exists());
        let new_path = f.records.join(format!(
            "tasks/files/{}/{}",
            f.id,
            old_path.file_name().unwrap().to_str().unwrap()
        ));
        assert_eq!(std::fs::read(&new_path).unwrap(), bytes);
        f.json(&["start", &f.id]);
        let result = checkpoint(&f, &checkpoint_request(&f, 2, json!([])));
        assert_eq!(result["outcome"], "verified", "{result}");
        let after = f.state();
        assert_eq!(after["complete"], true);
        for i in 0..2 {
            assert_eq!(
                after["items"][i]["record"]["path"],
                before["items"][i]["record"]["path"]
            );
            assert_eq!(
                after["items"][i]["record"]["next_owner"],
                before["items"][i]["record"]["next_owner"]
            );
        }
    }
}
#[test]
fn retention_rename_operations_retry() {
    let mut f = observed("in-tree");
    let request = std::fs::read(f.dir.join("request.json")).unwrap();
    f.json(&["start", &f.id]);
    let original = f.json(&[
        "retained",
        "checkpoint",
        &f.id,
        "--request",
        f.dir.join("request.json").to_str().unwrap(),
    ]);
    f.json(&["park", &f.id, "rename"]);
    seed_rename(&mut f, "new");
    f.json(&["start", &f.id]);
    std::fs::remove_file(f.dir.join("payload")).unwrap();
    let before = f.basis();
    let path = f.dir.join("retry.json");
    std::fs::write(&path, &request).unwrap();
    let result = f.json(&[
        "retained",
        "checkpoint",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    assert_eq!(result["publications"], original["publications"]);
    assert_eq!(result["counts"], original["counts"]);
    assert_eq!(f.basis(), before);
    assert!(result["warnings"].as_array().unwrap().iter().any(|v|v=="Completed operation replay; current filesystem bytes were not inspected"));
    let mut changed: serde_json::Value = serde_json::from_slice(&request).unwrap();
    changed["declarations"][0]["purpose"] = json!("Changed");
    std::fs::write(&path, changed.to_string()).unwrap();
    assert!(
        !f.cmd()
            .args([
                "retained",
                "checkpoint",
                &f.id,
                "--request",
                path.to_str().unwrap()
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn retention_rename_operations_cross_project_retry() {
    use common::retained::{cross_receiver, transfer, transfer_request};
    let mut f = observed("detached");
    f.json(&["start", &f.id]);
    let (other, to) = cross_receiver(&f, false);
    f.json(&["-C", other.to_str().unwrap(), "start", &to]);
    let request = transfer_request(&f, &to);
    let original = transfer(&f, &to, &request);
    f.json(&["park", &f.id, "rename"]);
    f.json(&["-C", other.to_str().unwrap(), "park", &to, "rename"]);
    let saved = (f.dir.clone(), f.records.clone(), f.id.clone());
    f.dir = other.clone();
    f.records = other;
    f.id = to;
    seed_rename(&mut f, "other");
    let new_to = f.id.clone();
    let other = f.dir.clone();
    (f.dir, f.records, f.id) = saved;
    seed_rename(&mut f, "new");
    f.json(&["start", &f.id]);
    f.json(&["-C", other.to_str().unwrap(), "start", &new_to]);
    let result = transfer(&f, &new_to, &request);
    assert_eq!(result["publications"], original["publications"]);
    assert_eq!(result["counts"], original["counts"]);
}
#[test]
fn retention_rename_operations_missing_manifest_refuses() {
    let mut f = RetainedEnv::new("detached");
    f.json(&["start", &f.id]);
    let directory = f.dir.join("scratch");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("file"), "payload").unwrap();
    checkpoint(
        &f,
        &checkpoint_request(&f, 1, json!([declaration(&directory, "scratch")])),
    );
    let manifest = f.state()["items"][0]["record"]["manifest"]
        .as_str()
        .unwrap()
        .to_string();
    f.json(&["park", &f.id, "rename"]);
    seed_rename(&mut f, "new");
    f.json(&["start", &f.id]);
    let target = f.records.join(format!(
        "tasks/files/{}/{}",
        f.id,
        std::path::Path::new(&manifest)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
    ));
    std::fs::write(target, b"corrupt").unwrap();
    let request = checkpoint_request(&f, 2, json!([]));
    let path = f.request("corrupt.json", &request);
    let before = f.basis();
    let out = f
        .cmd()
        .args([
            "retained",
            "checkpoint",
            &f.id,
            "--request",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(f.basis(), before);
}

#[test]
fn retention_rename_operations_reconcile_carried_custody() {
    use common::retained::{host, transfer_request};
    let mut f = observed("detached");
    seed_rename(&mut f, "new");
    f.json(&["start", &f.id]);
    let to = f.json(&["add", "Receiver"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    f.json(&["start", &to]);
    let request = transfer_request(&f, &to);
    let path = f.request("transfer.json", &request);
    let out = f
        .cmd()
        .env("TASKS_RETAINED_STOP_AFTER", "receiver_published")
        .args([
            "retained",
            "transfer",
            &f.id,
            &to,
            "--request",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(86));
    std::fs::remove_file(f.dir.join("payload")).unwrap();
    let request = json!({"version":1,"operation":{"coordinator":f.id,"operation_id":"a".repeat(32)},"reconciliation_id":"c".repeat(32),"inputs":[{"task":f.id,"basis":f.state()["basis"]},{"task":to,"basis":f.json(&["retained","state",&to])["basis"]}],"reason":"Keep custody after loss"});
    let path = f.request("reconcile.json", &request);
    let original = f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    assert_eq!(original["outcome"], "reconciled");
    f.json(&["park", &f.id, "rename"]);
    f.json(&["park", &to, "rename"]);
    seed_rename(&mut f, "third");
    let to = format!("third-{}", to.split_once('-').unwrap().1);
    f.json(&["start", &f.id]);
    f.json(&["start", &to]);
    let replay = f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    assert_eq!(replay["publications"], original["publications"]);
    assert_eq!(replay["counts"], original["counts"]);
    let _ = host();
}

#[test]
fn retention_rename_operations_external_manifest_is_not_aliased() {
    let mut f = RetainedEnv::new("detached");
    f.json(&["start", &f.id]);
    let directory = f.dir.join("scratch");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("file"), "payload").unwrap();
    checkpoint(
        &f,
        &checkpoint_request(&f, 1, json!([declaration(&directory, "scratch")])),
    );
    let mut record = f.state()["items"][0]["record"].clone();
    let name = std::path::Path::new(record["manifest"].as_str().unwrap())
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    record["manifest"] = json!(
        f.dir
            .join(format!("external/tasks/files/{}/{name}", f.id))
            .to_str()
            .unwrap()
    );
    f.note(record);
    f.json(&["park", &f.id, "rename"]);
    seed_rename(&mut f, "new");
    f.json(&["start", &f.id]);
    assert!(
        f.records
            .join(format!("tasks/files/{}/{name}", f.id))
            .exists()
    );
    let result = checkpoint(&f, &checkpoint_request(&f, 2, json!([])));
    assert_eq!(result["outcome"], "accounted_unknown");
}

fn renamed_live(f: &mut RetainedEnv, target: &str) {
    let detached = f.state()["basis"]["layout"] == "detached";
    let prefix = f.id.split('-').next().unwrap().to_string();
    f.json(&["rename", &prefix, target]);
    f.id = format!("{target}-{}", f.id.split_once('-').unwrap().1);
    if detached {
        f.records = f.records.with_file_name(target);
    }
}
fn commit_rename(f: &RetainedEnv, source: &str) {
    let detached = std::fs::read_to_string(f.records.join("tasks/.config.toml"))
        .unwrap()
        .contains("kind = \"detached\"");
    if detached {
        git(
            f.records.parent().unwrap(),
            &[
                "add",
                "--all",
                "--",
                source,
                f.records.file_name().unwrap().to_str().unwrap(),
            ],
        );
    } else {
        git(&f.records, &["add", "--all", "--", "tasks"]);
    }
    let out = common::git_fixture::command(f.env.home.path(), &f.records)
        .args(["commit", "-qm", "retention rename"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
fn retention_rename_command_hook() {
    for layout in ["in-tree", "detached", "linked"] {
        let mut f = observed(layout);
        let original = f.basis();
        let old = f.id.clone();
        let bytes = std::fs::read(f.records.join(format!("tasks/{old}.md"))).unwrap();
        // The hook follows the stable code checkout, not the detached records directory being moved.
        f.check_hook();
        renamed_live(&mut f, "new");
        assert_eq!(f.basis(), original);
        let config: toml::Value =
            toml::from_str(&std::fs::read_to_string(f.records.join("tasks/.config.toml")).unwrap())
                .unwrap();
        assert_eq!(
            config["retention_lineage"][0]["commit"].as_str(),
            Some(original.as_str())
        );
        let check = f.cmd().args(["check"]).output().unwrap();
        assert!(
            check.status.success(),
            "{layout}: {}",
            String::from_utf8_lossy(&check.stdout)
        );
        commit_rename(&f, "sci");
        assert_eq!(f.state()["complete"], true);
        let basis = f.json(&["retained", "state", &f.id, "--at", &original]);
        assert_eq!(basis["task"], old);
        let sub = if layout == "detached" { "sci/" } else { "" };
        let out = common::git_fixture::command(f.env.home.path(), &f.records)
            .args(["show", &format!("{original}:{sub}tasks/{old}.md")])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, bytes);
    }
}
#[test]
fn retention_rename_command_dirty_config_refuses_before_intent() {
    for staged in [false, true] {
        let f = observed("in-tree");
        let p = f.records.join("tasks/.config.toml");
        let mut config = std::fs::read_to_string(&p).unwrap();
        config.push_str("\n# dirty source config\n");
        std::fs::write(p, config).unwrap();
        if staged {
            git(&f.records, &["add", "tasks/.config.toml"]);
        }
        let before = f.basis();
        let registry = f.env.home.path().join(".config/tasks/projects.toml");
        let registry_bytes = std::fs::read(&registry).unwrap();
        assert!(
            !f.cmd()
                .args(["rename", "sci", "new"])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(f.basis(), before);
        assert_eq!(std::fs::read(registry).unwrap(), registry_bytes);
        assert!(
            !f.env
                .home
                .path()
                .join(".local/state/tasks/rename/sci.toml")
                .exists()
        );
        assert!(f.records.join(format!("tasks/{}.md", f.id)).exists());
    }
}

#[test]
fn retention_rename_command_recovery() {
    for layout in ["in-tree", "detached"] {
        for boundary in [
            "inventory",
            "file:0",
            "attachments",
            "files",
            "config",
            "records",
            "registry",
            "store",
            "claims",
        ] {
            if layout != "detached" && boundary == "records" {
                continue;
            }
            let mut f = observed(layout);
            let before = f.basis();
            let old = f.id.clone();
            let body = std::fs::read_to_string(f.records.join(format!("tasks/{old}.md")))
                .unwrap()
                .split_once("\n---\n")
                .unwrap()
                .1
                .to_string();
            let files = std::fs::read_dir(f.records.join(format!("tasks/files/{old}")))
                .unwrap()
                .map(|e| {
                    let p = e.unwrap().path();
                    (
                        p.file_name().unwrap().to_os_string(),
                        std::fs::read(&p).unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            let stop = if boundary == "attachments" {
                format!("attachments:{}", old.split_once('-').unwrap().1)
            } else {
                boundary.into()
            };
            let out = f
                .cmd()
                .env("TASKS_RENAME_STOP_AFTER", stop)
                .args(["rename", "sci", "new"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{layout}/{boundary}: {out:?}");
            assert!(
                f.env
                    .home
                    .path()
                    .join(".local/state/tasks/rename/sci.toml")
                    .exists()
            );
            f.json(&["rename", "sci", "new"]);
            f.id = format!("new-{}", old.split_once('-').unwrap().1);
            if layout == "detached" {
                f.records = f.records.with_file_name("new");
            }
            let config: toml::Value = toml::from_str(
                &std::fs::read_to_string(f.records.join("tasks/.config.toml")).unwrap(),
            )
            .unwrap();
            assert_eq!(config["retention_lineage"].as_array().unwrap().len(), 1);
            assert_eq!(
                config["retention_lineage"][0]["commit"].as_str(),
                Some(before.as_str())
            );
            let raw =
                std::fs::read_to_string(f.records.join(format!("tasks/{}.md", f.id))).unwrap();
            assert_eq!(raw.split_once("\n---\n").unwrap().1, body);
            for (name, bytes) in files {
                assert_eq!(
                    std::fs::read(f.records.join(format!("tasks/files/{}", f.id)).join(name))
                        .unwrap(),
                    bytes
                );
            }
            assert!(f.cmd().args(["check"]).output().unwrap().status.success());
            commit_rename(&f, "sci");
            assert_eq!(f.state()["complete"], true);
        }
    }
}
#[test]
fn retention_rename_command_repeat() {
    let mut f = observed("detached");
    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");
    renamed_live(&mut f, "third");
    commit_rename(&f, "new");
    assert_eq!(f.state()["complete"], true);
    let config: toml::Value =
        toml::from_str(&std::fs::read_to_string(f.records.join("tasks/.config.toml")).unwrap())
            .unwrap();
    assert_eq!(config["retention_lineage"].as_array().unwrap().len(), 2);
}
#[test]
fn retention_rename_command_corrupt_payload_refuses() {
    let f = observed("in-tree");
    f.cmd()
        .env("TASKS_RENAME_STOP_AFTER", "inventory")
        .args(["rename", "sci", "new"])
        .assert()
        .success();
    let path = f.env.home.path().join(".local/state/tasks/rename/sci.toml");
    let mut v: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["config_payload"] = toml::Value::String("prefix = 'other'".into());
    std::fs::write(&path, toml::to_string(&v).unwrap()).unwrap();
    assert!(
        !f.cmd()
            .args(["rename", "sci", "new"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(f.records.join(format!("tasks/{}.md", f.id)).exists());
    assert!(path.exists());
}

#[test]
fn retention_rename_command_missing_or_malformed_lineage_refuses() {
    use sha2::{Digest, Sha256};
    for mutation in ["missing", "empty", "malformed"] {
        let f = observed("in-tree");
        f.cmd()
            .env("TASKS_RENAME_STOP_AFTER", "inventory")
            .args(["rename", "sci", "new"])
            .assert()
            .success();
        let path = f.env.home.path().join(".local/state/tasks/rename/sci.toml");
        let mut inventory: toml::Value =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut config: toml::Value =
            toml::from_str(inventory["config_payload"].as_str().unwrap()).unwrap();
        match mutation {
            "missing" => {
                config.as_table_mut().unwrap().remove("retention_lineage");
            }
            "empty" => {
                config["retention_lineage"] = toml::Value::Array(vec![]);
            }
            _ => {
                config["retention_lineage"] = "malformed".into();
            }
        }
        let payload = toml::to_string(&config).unwrap();
        inventory["config_to"] = format!("{:x}", Sha256::digest(payload.as_bytes())).into();
        inventory["config_payload"] = payload.into();
        let tampered = toml::to_string(&inventory).unwrap();
        std::fs::write(&path, &tampered).unwrap();
        let task_path = f.records.join(format!("tasks/{}.md", f.id));
        let before = std::fs::read(&task_path).unwrap();
        let out = f.cmd().args(["rename", "sci", "new"]).output().unwrap();
        assert!(!out.status.success(), "{mutation}: {out:?}");
        assert_eq!(std::fs::read(task_path).unwrap(), before);
        assert_eq!(std::fs::read_to_string(path).unwrap(), tampered);
    }
}

#[test]
fn retention_rename_command_adopt() {
    for layout in ["in-tree", "detached"] {
        let mut f = observed(layout);
        let second = common::TestEnv::new();
        let records_root = f.records.parent().unwrap().to_path_buf();
        let mut args = vec!["init", "--prefix", "sci", "--force"];
        if layout == "detached" {
            args.extend(["--records", records_root.to_str().unwrap()]);
        }
        second.json(&f.dir, &args);
        renamed_live(&mut f, "new");
        commit_rename(&f, "sci");
        let before = f.basis();
        let config = std::fs::read(f.records.join("tasks/.config.toml")).unwrap();
        let registry = second.home.path().join(".config/tasks/projects.toml");
        let v: toml::Value = toml::from_str(&std::fs::read_to_string(&registry).unwrap()).unwrap();
        assert!(v.get("aliases").and_then(|v| v.get("sci")).is_none());
        second.json(&f.dir, &["rename", "sci", "new", "--adopt"]);
        assert_eq!(f.basis(), before);
        assert_eq!(
            std::fs::read(f.records.join("tasks/.config.toml")).unwrap(),
            config
        );
        assert_eq!(
            second.json(&f.dir, &["retained", "state", &f.id])["complete"],
            true
        );
    }
}
#[test]
fn retention_rename_command_pending_or_malformed_refuses() {
    for malformed in [false, true] {
        let f = observed("detached");
        if malformed {
            f.seed_note("retention operation: {\"phase\":\"reconciled\"}");
        } else {
            f.json(&["start", &f.id]);
            let request = checkpoint_request(&f, 2, json!([]));
            let path = f.request("pending.json", &request);
            let out = f
                .cmd()
                .env("TASKS_RETAINED_STOP_AFTER", "intent")
                .args([
                    "retained",
                    "checkpoint",
                    &f.id,
                    "--request",
                    path.to_str().unwrap(),
                ])
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(86));
            f.json(&["park", &f.id, "recover"]);
        }
        let before = f.basis();
        assert!(
            !f.cmd()
                .args(["rename", "sci", "new"])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(f.basis(), before);
        assert!(
            !f.env
                .home
                .path()
                .join(".local/state/tasks/rename/sci.toml")
                .exists()
        );
    }
}
// Plain retained: item diagnostics survive a rename byte for byte, so they never block it;
// a malformed checkpoint envelope still does.
#[test]
fn retention_rename_command_plain_item_diagnostics_do_not_block() {
    for layout in ["in-tree", "detached", "linked"] {
        let mut f = observed(layout);
        f.seed_note(
            r#"retained: {"schema":1,"id":"wt-x","kind":"worktree","state":"released","host":"host-a","path":"/abs/wt-x","created":"2026-11-05T16:38:00Z"}"#,
        );
        f.seed_note(
            r#"retained: {"version":1,"host":"host-a","kind":"worktree","path":".worktrees/x","state":"released","verification":"verified","purpose":"merged","next_owner":"none","cleanup_trigger":"after merge"}"#,
        );
        let before = f.state();
        assert_eq!(before["complete"], false, "{layout}: {before}");
        assert_eq!(before["diagnostics"].as_array().unwrap().len(), 2);
        renamed_live(&mut f, "new");
        let check = f.cmd().args(["check"]).output().unwrap();
        assert!(
            check.status.success(),
            "{layout}: {}",
            String::from_utf8_lossy(&check.stdout)
        );
        commit_rename(&f, "sci");
        let after = f.state();
        assert_eq!(after["task"], f.id);
        let summary = |v: &serde_json::Value| {
            v["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| {
                    (
                        d["code"].clone(),
                        d["source"]["ordinal"].clone(),
                        d["detail"].clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(summary(&after), summary(&before), "{layout}");
        assert_eq!(after["operations"].as_array().unwrap().len(), 3);
        let check = f.cmd().args(["check"]).output().unwrap();
        assert!(
            check.status.success(),
            "{layout}: {}",
            String::from_utf8_lossy(&check.stdout)
        );
    }
    // A newer-version item note means an older reader is renaming: refuse, as for a bad envelope.
    for note in [
        r#"retention checkpoint: {"version":1}"#,
        r#"retained: {"version":2,"host":"host-a","kind":"worktree","path":".worktrees/x","state":"kept"}"#,
    ] {
        let f = observed("in-tree");
        f.seed_note(note);
        let before = f.basis();
        let out = f.cmd().args(["rename", "sci", "new"]).output().unwrap();
        assert!(!out.status.success(), "{note}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("incomplete retention history"),
            "{note}: {out:?}"
        );
        assert_eq!(f.basis(), before);
    }
}
#[test]
fn retention_rename_command_bad_live_protected_bytes_refuse() {
    let f = observed("in-tree");
    let file = std::fs::read_dir(f.records.join(format!("tasks/files/{}", f.id)))
        .unwrap()
        .map(|v| v.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .ends_with(".request.json")
        })
        .unwrap();
    std::fs::write(file, b"{}").unwrap();
    git(&f.records, &["add", "tasks"]);
    git(&f.records, &["commit", "-qm", "corrupt current attachment"]);
    assert!(
        !f.cmd()
            .args(["rename", "sci", "new"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !f.env
            .home
            .path()
            .join(".local/state/tasks/rename/sci.toml")
            .exists()
    );
}
#[test]
fn retention_rename_command_nongit_boundary() {
    for protected in [false, true] {
        let mut env = common::TestEnv::new();
        let dir = env.init("sci");
        let id = env.json(&dir, &["add", "Fixture"])["id"]
            .as_str()
            .unwrap()
            .to_string();
        if protected {
            let p = dir.join("manifest");
            std::fs::write(&p, "opaque").unwrap();
            env.json(
                &dir,
                &[
                    "attach",
                    &id,
                    p.to_str().unwrap(),
                    "--name",
                    "retained-manifest-a.json",
                ],
            );
        }
        let out = env
            .cmd(&dir)
            .args(["rename", "sci", "new"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), !protected, "{out:?}");
    }
}

#[test]
fn retention_rename_command_edge_safety() {
    let f = observed("in-tree");
    f.cmd()
        .env("TASKS_RENAME_STOP_AFTER", "inventory")
        .args(["rename", "sci", "new"])
        .assert()
        .success();
    let file = std::fs::read_dir(f.records.join(format!("tasks/files/{}", f.id)))
        .unwrap()
        .map(|v| v.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .ends_with(".request.json")
        })
        .unwrap();
    std::fs::write(file, b"{}").unwrap();
    assert!(
        !f.cmd()
            .args(["rename", "sci", "new"])
            .output()
            .unwrap()
            .status
            .success(),
        "resume must verify protected bytes before moving them"
    );
}
#[test]
fn retention_rename_command_git_root_boundary() {
    let f = RetainedEnv::new("detached");
    git(&f.records, &["init", "-q", "-b", "main"]);
    git(&f.records, &["add", "tasks"]);
    git(&f.records, &["commit", "-qm", "owned records git root"]);
    f.json(&["start", &f.id]);
    let file = f.dir.join("payload");
    std::fs::write(&file, "payload").unwrap();
    checkpoint(
        &f,
        &checkpoint_request(&f, 1, json!([declaration(&file, "evidence")])),
    );
    f.json(&["park", &f.id, "rename"]);
    let out = f.cmd().args(["rename", "sci", "new"]).output().unwrap();

    assert!(
        !out.status.success(),
        "records Git root relocation needs an explicit route"
    );
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "retained_publication_unsupported");
    assert!(f.records.exists());
}

#[test]
fn retention_rename_command_ready_manifest_is_pinned() {
    let mut f = RetainedEnv::new("detached");
    f.json(&["start", &f.id]);
    let directory = f.dir.join("scratch");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("member"), "payload").unwrap();
    let request = checkpoint_request(&f, 1, json!([declaration(&directory, "scratch")]));
    let path = f.request("intent.json", &request);
    let out = f
        .cmd()
        .env("TASKS_RETAINED_STOP_AFTER", "intent")
        .args([
            "retained",
            "checkpoint",
            &f.id,
            "--request",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(86));
    let request = json!({"version":1,"operation":{"coordinator":f.id,"operation_id":format!("{:032x}",1)},"reconciliation_id":"c".repeat(32),"inputs":[{"task":f.id,"basis":f.state()["basis"]}],"reason":"Keep declared directory"});
    let path = f.request("reconcile.json", &request);
    f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    f.json(&["park", &f.id, "rename"]);
    let manifest = f.state()["items"][0]["record"]["manifest"]
        .as_str()
        .unwrap()
        .to_string();
    let name = std::path::Path::new(&manifest)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let old = f.id.clone();
    let commit = f.basis();
    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");
    assert_eq!(f.state()["complete"], true);
    let git = |args: &[&str]| {
        let out = common::git_fixture::command(f.env.home.path(), &f.records)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let oid = git(&[
        "rev-parse",
        &format!("{commit}:sci/tasks/files/{old}/{name}"),
    ]);
    let dir = std::path::PathBuf::from(git(&["rev-parse", "--absolute-git-dir"]));
    common::git_fixture::assert_repo(f.env.home.path(), f.records.parent().unwrap());
    assert!(dir.starts_with(f.records.parent().unwrap()));
    let object = dir.join(format!("objects/{}/{}", &oid[..2], &oid[2..]));
    assert!(object.is_file());
    std::fs::remove_file(object).unwrap();
    assert!(
        !f.cmd()
            .args(["retained", "state", &f.id])
            .output()
            .unwrap()
            .status
            .success(),
        "missing original ready manifest cannot be replaced by the working attachment"
    );
}

#[test]
fn retention_rename_command_config_version_is_strict() {
    let mut f = observed("in-tree");
    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");
    let p = f.records.join("tasks/.config.toml");
    let config: toml::Value = toml::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    for (field, value) in [
        ("version", toml::Value::Integer(2)),
        ("to_prefix", toml::Value::String("other".into())),
        ("to_subdir", toml::Value::String("../escape".into())),
    ] {
        let mut changed = config.clone();
        changed["retention_lineage"][0][field] = value;
        std::fs::write(&p, toml::to_string(&changed).unwrap()).unwrap();
        let out = f.cmd().args(["list"]).output().unwrap();
        assert!(
            !out.status.success(),
            "list accepted invalid lineage {field}"
        );
    }
}

#[test]
fn retention_rename_lineage_source_config_is_strict() {
    let mut f = observed("linked");
    let p = f.records.join("tasks/.config.toml");
    let valid = std::fs::read_to_string(&p).unwrap();
    let mut bad: toml::Value = toml::from_str(&valid).unwrap();
    bad["checkout"] = toml::Value::Integer(7);
    std::fs::write(&p, toml::to_string(&bad).unwrap()).unwrap();
    git(&f.records, &["add", "tasks/.config.toml"]);
    git(
        &f.records,
        &["commit", "-qm", "invalid historical source config"],
    );
    // A fabricated lineage must not bless an invalid committed source through a valid live config.
    std::fs::write(&p, valid).unwrap();
    seed_rename(&mut f, "new");
    assert!(
        !f.cmd()
            .args(["retained", "state", &f.id])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn retention_rename_operations_current_branch_ref() {
    let mut f = observed("detached");
    seed_rename(&mut f, "new");
    f.json(&["start", &f.id]);
    git(&f.records, &["branch", "a-preserved"]);
    let result = checkpoint(&f, &checkpoint_request(&f, 2, json!([])));
    assert_eq!(result["outcome"], "verified");
    assert_eq!(f.state()["basis"]["retained_ref"], "refs/heads/main");
}

#[test]
fn retention_rename_command_pilot() {
    let mut f = RetainedEnv::new("detached");
    println!(
        "pilot executable: {}",
        std::path::Path::new(f.cmd().get_program())
            .canonicalize()
            .unwrap()
            .display()
    );
    let version = f.cmd().arg("--version").output().unwrap();
    assert!(version.status.success());
    println!(
        "pilot version: {}",
        String::from_utf8_lossy(&version.stdout).trim()
    );
    f.json(&["start", &f.id]);
    let file = f.dir.join("payload");
    std::fs::write(&file, "preserved").unwrap();
    let request = checkpoint_request(&f, 1, json!([declaration(&file, "evidence")]));
    let old = f.request("original.json", &request);
    let result = f.json(&[
        "retained",
        "checkpoint",
        &f.id,
        "--request",
        old.to_str().unwrap(),
    ]);
    assert_eq!(result["outcome"], "verified");
    f.json(&["park", &f.id, "rename"]);
    f.check_hook();
    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");
    assert_eq!(f.state()["complete"], true);
    f.json(&["start", &f.id]);
    assert_eq!(
        checkpoint(&f, &checkpoint_request(&f, 2, json!([])))["outcome"],
        "verified"
    );
    let before = f.basis();
    let replay = f.json(&[
        "retained",
        "checkpoint",
        &f.id,
        "--request",
        old.to_str().unwrap(),
    ]);
    assert_eq!(replay["publications"], result["publications"]);
    assert_eq!(replay["counts"], result["counts"]);
    assert_eq!(f.basis(), before);
    println!("pilot verdict: passed");
}

fn cross_reconciled(f: &RetainedEnv, to: &str) -> (serde_json::Value, serde_json::Value) {
    use common::retained::transfer_request;
    let path = f.request("transfer.json", &transfer_request(f, to));
    let out = f
        .cmd()
        .env("TASKS_RETAINED_STOP_AFTER", "receiver_published")
        .args([
            "retained",
            "transfer",
            &f.id,
            to,
            "--request",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(86));
    std::fs::remove_file(f.dir.join("payload")).unwrap();
    let request = json!({"version":1,"operation":{"coordinator":f.id,"operation_id":"a".repeat(32)},"reconciliation_id":"c".repeat(32),"inputs":[{"task":f.id,"basis":f.state()["basis"]},{"task":to,"basis":f.json(&["retained","state",to])["basis"]}],"reason":"Keep both custodies"});
    let path = f.request("reconcile.json", &request);
    let result = f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    (request, result)
}

#[test]
fn retention_rename_review_receiver_reconcile_retry() {
    use common::retained::cross_receiver;
    let mut f = observed("detached");
    f.json(&["start", &f.id]);
    let (other, to) = cross_receiver(&f, false);
    let (request, original) = cross_reconciled(&f, &to);
    f.json(&["park", &f.id, "rename"]);
    f.json(&["park", &to, "rename"]);
    let saved = (f.dir.clone(), f.records.clone(), f.id.clone());
    f.dir = other.clone();
    f.records = other;
    f.id = to;
    renamed_live(&mut f, "other");
    commit_rename(&f, "fam");
    let new_to = f.id.clone();
    (f.dir, f.records, f.id) = saved;
    f.json(&["start", &f.id]);
    f.json(&["start", &new_to]);
    let before = f.basis();
    let receiver_before = f.json(&["retained", "state", &new_to])["basis"].clone();
    let path = f.request("reconcile-retry.json", &request);
    let replay = f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    assert_eq!(replay["publications"], original["publications"]);
    assert_eq!(replay["counts"], original["counts"]);
    assert_eq!(f.basis(), before);
    assert_eq!(
        f.json(&["retained", "state", &new_to])["basis"],
        receiver_before
    );
}

#[test]
fn retention_rename_review_cross_project_adopt() {
    use common::retained::{cross_receiver, transfer, transfer_request};
    for reconciled in [false, true] {
        for layout in ["detached", "linked"] {
            let mut f = observed(layout);
            f.json(&["start", &f.id]);
            let (other, to) = cross_receiver(&f, false);
            if reconciled {
                cross_reconciled(&f, &to);
            } else {
                transfer(&f, &to, &transfer_request(&f, &to));
            }
            f.json(&["park", &f.id, "rename"]);
            f.json(&["park", &to, "rename"]);
            let second = common::TestEnv::new();
            let registry = second.home.path().join(".config/tasks/projects.toml");
            std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
            std::fs::copy(
                f.env.home.path().join(".config/tasks/projects.toml"),
                &registry,
            )
            .unwrap();
            renamed_live(&mut f, "new");
            commit_rename(&f, "sci");
            let before = f.basis();
            let config = std::fs::read(f.records.join("tasks/.config.toml")).unwrap();
            let adoption_root = if layout == "linked" {
                &f.records
            } else {
                &f.dir
            };
            second.json(adoption_root, &["rename", "sci", "new", "--adopt"]);
            assert_eq!(f.basis(), before);
            assert_eq!(
                std::fs::read(f.records.join("tasks/.config.toml")).unwrap(),
                config
            );
            assert_eq!(
                second.json(&f.dir, &["retained", "state", &f.id])["complete"],
                true
            );
            assert_eq!(
                second.json(&other, &["retained", "state", &to])["complete"],
                true
            );
        }
    }
}

#[test]
fn retention_rename_review_unledgered_protected_refuses() {
    for history in [false, true] {
        for name in [
            "retained-op-orphan.request.json",
            "retained-manifest-orphan.json",
            "retained-checkpoint-orphan.json",
        ] {
            let f = if history {
                observed("in-tree")
            } else {
                RetainedEnv::new("in-tree")
            };
            let dir = f.records.join(format!("tasks/files/{}", f.id));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), "uncertain evidence").unwrap();
            git(&f.records, &["add", "tasks"]);
            git(&f.records, &["commit", "-qm", "unledgered evidence"]);
            let before = f.basis();
            let config = std::fs::read(f.records.join("tasks/.config.toml")).unwrap();
            let registry = f.env.home.path().join(".config/tasks/projects.toml");
            let original = std::fs::read(&registry).unwrap();
            let out = f.cmd().args(["rename", "sci", "new"]).output().unwrap();
            assert!(
                !out.status.success(),
                "unledgered protected evidence was renamed: {name}"
            );
            assert_eq!(f.basis(), before);
            assert_eq!(std::fs::read(registry).unwrap(), original);
            assert_eq!(
                std::fs::read(f.records.join("tasks/.config.toml")).unwrap(),
                config
            );
            assert!(dir.join(name).is_file());
            assert!(f.records.join(format!("tasks/{}.md", f.id)).is_file());
            assert!(
                !f.env
                    .home
                    .path()
                    .join(".local/state/tasks/rename/sci.toml")
                    .exists()
            );
        }
    }
}

#[test]
fn retention_rename_review_ready_manifest_other_root() {
    let mut f = RetainedEnv::new("detached");
    f.json(&["start", &f.id]);
    let directory = f.dir.join("scratch");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("member"), "payload").unwrap();
    let request = checkpoint_request(&f, 1, json!([declaration(&directory, "scratch")]));
    let path = f.request("intent.json", &request);
    let out = f
        .cmd()
        .env("TASKS_RETAINED_STOP_AFTER", "intent")
        .args([
            "retained",
            "checkpoint",
            &f.id,
            "--request",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(86));
    let request = json!({"version":1,"operation":{"coordinator":f.id,"operation_id":format!("{:032x}",1)},"reconciliation_id":"c".repeat(32),"inputs":[{"task":f.id,"basis":f.state()["basis"]}],"reason":"Keep declared directory"});
    let path = f.request("reconcile.json", &request);
    f.json(&[
        "retained",
        "reconcile",
        &f.id,
        "--request",
        path.to_str().unwrap(),
    ]);
    f.json(&["park", &f.id, "rename"]);
    let manifest = f.state()["items"][0]["record"]["manifest"]
        .as_str()
        .unwrap()
        .to_string();
    let name = std::path::Path::new(&manifest)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let old = f.id.clone();
    let commit = f.basis();
    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");
    assert_eq!(f.state()["complete"], true);
    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dest = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &dest);
            } else {
                std::fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    let paired = tempfile::tempdir().unwrap();
    copy_tree(f.dir.parent().unwrap(), paired.path());
    f.dir = paired.path().join("code");
    f.records = paired.path().join("records/new");
    let second = common::TestEnv::new();
    second.json(
        &f.dir,
        &[
            "init",
            "--prefix",
            "new",
            "--records",
            paired.path().join("records").to_str().unwrap(),
            "--force",
        ],
    );
    f.env = second;
    assert_eq!(
        f.state()["complete"],
        true,
        "intact evidence remains portable"
    );
    let git = |args: &[&str]| {
        let out = common::git_fixture::command(f.env.home.path(), &f.records)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let oid = git(&[
        "rev-parse",
        &format!("{commit}:sci/tasks/files/{old}/{name}"),
    ]);
    let dir = std::path::PathBuf::from(git(&["rev-parse", "--absolute-git-dir"]));
    common::git_fixture::assert_repo(f.env.home.path(), f.records.parent().unwrap());
    assert!(dir.starts_with(f.records.parent().unwrap()));
    let object = dir.join(format!("objects/{}/{}", &oid[..2], &oid[2..]));
    assert!(object.is_file());
    std::fs::remove_file(object).unwrap();
    assert!(
        !f.cmd()
            .args(["retained", "state", &f.id])
            .output()
            .unwrap()
            .status
            .success(),
        "missing original ready manifest cannot be replaced by the working attachment"
    );
}

fn retained_handoff(layout: &str) -> (RetainedEnv, std::path::PathBuf) {
    let mut f = observed(layout);
    let predecessor = f.env.init("old");
    git(&predecessor, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(f.env.home.path(), &predecessor);
    f.env.json(
        &predecessor,
        &["retire", "--successor", "sci", "--reason", "superseded"],
    );
    git(&predecessor, &["add", "tasks"]);
    git(&predecessor, &["commit", "-qm", "retired predecessor"]);
    f.env.json(&predecessor, &["rename", "old", "old1"]);
    f.env.json(&predecessor, &["commit", "--project", "old1"]);
    (f, predecessor)
}

#[test]
fn retention_handoff_recovers_with_frozen_lineage() {
    for (layout, stage) in [
        ("in-tree", "inventory"),
        ("detached", "files"),
        ("detached", "config"),
        ("detached", "records"),
        ("detached", "registry"),
    ] {
        let (mut f, predecessor) = retained_handoff(layout);
        let source = f.id.clone();
        let basis = f.basis();
        f.cmd()
            .env("TASKS_RENAME_STOP_AFTER", stage)
            .args(["rename", "sci", "old"])
            .assert()
            .success();
        f.json(&["rename", "sci", "old"]);
        f.id = format!("old-{}", source.split_once('-').unwrap().1);
        if layout == "detached" {
            f.records = f.records.with_file_name("old");
        }
        let config: toml::Value =
            toml::from_str(&std::fs::read_to_string(f.records.join("tasks/.config.toml")).unwrap())
                .unwrap();
        assert_eq!(config["retention_lineage"].as_array().unwrap().len(), 1);
        assert_eq!(
            config["retention_lineage"][0]["commit"].as_str(),
            Some(basis.as_str())
        );
        assert_eq!(config["predecessor"]["prefix"].as_str(), Some("old1"));
        f.json(&["commit", "--project", "old"]);
        f.env.json(
            &predecessor,
            &[
                "commit",
                "--project",
                "old1",
                "tasks/.config.toml",
                "-m",
                "update successor",
            ],
        );
        assert_eq!(f.state()["complete"], true);
        assert_eq!(
            f.json(&["retained", "state", &f.id, "--at", &basis])["task"],
            source
        );
        f.json(&["check"]);
    }
}

#[test]
fn retention_handoff_missing_or_malformed_lineage_refuses_before_mutation() {
    use sha2::{Digest, Sha256};
    for stage in ["inventory", "files", "config", "records", "registry"] {
        for mutation in ["empty", "missing", "malformed", "erased_notes"] {
            let (f, predecessor) = retained_handoff("detached");
            f.cmd()
                .env("TASKS_RENAME_STOP_AFTER", stage)
                .args(["rename", "sci", "old"])
                .assert()
                .success();
            let journal = f.env.home.path().join(".local/state/tasks/rename/sci.toml");
            let mut inventory: toml::Value =
                toml::from_str(&std::fs::read_to_string(&journal).unwrap()).unwrap();
            let mut config: toml::Value =
                toml::from_str(inventory["config_payload"].as_str().unwrap()).unwrap();
            assert_eq!(config["retention_lineage"].as_array().unwrap().len(), 1);
            assert!(inventory.get("predecessor_handoff").is_some());
            match mutation {
                "missing" => {
                    config.as_table_mut().unwrap().remove("retention_lineage");
                }
                "empty" => {
                    config["retention_lineage"] = toml::Value::Array(vec![]);
                }
                "malformed" => {
                    config["retention_lineage"] = "malformed".into();
                }
                _ => {
                    config.as_table_mut().unwrap().remove("retention_lineage");
                }
            }
            let payload = toml::to_string(&config).unwrap();
            inventory["config_to"] = format!("{:x}", Sha256::digest(payload.as_bytes())).into();
            inventory["config_payload"] = payload.into();
            std::fs::write(&journal, toml::to_string(&inventory).unwrap()).unwrap();
            let records = if f.records.is_dir() {
                f.records.clone()
            } else {
                f.records.with_file_name("old")
            };
            let target_id = format!("old-{}", f.id.split_once('-').unwrap().1);
            let task = if records.join(format!("tasks/{}.md", f.id)).is_file() {
                f.id.clone()
            } else {
                target_id
            };
            if mutation == "erased_notes" {
                let path = records.join(format!("tasks/{task}.md"));
                let raw = std::fs::read_to_string(&path).unwrap();
                let erased = raw
                    .replace("retention", "erased")
                    .replace("retained", "erased");
                assert_ne!(raw, erased);
                std::fs::write(path, erased).unwrap();
            }
            let paths = [
                journal,
                records.join("tasks/.config.toml"),
                records.join(format!("tasks/{task}.md")),
                predecessor.join("tasks/.config.toml"),
                f.env.home.path().join(".config/tasks/projects.toml"),
            ];
            let before: Vec<_> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
            let out = f.cmd().args(["rename", "sci", "old"]).output().unwrap();
            assert!(!out.status.success(), "{stage}/{mutation}: {out:?}");
            if mutation == "erased_notes" {
                assert!(
                    String::from_utf8_lossy(&out.stderr)
                        .contains("handoff task differs from frozen inventory"),
                    "{out:?}"
                );
            }
            assert_eq!(
                paths
                    .iter()
                    .map(|p| std::fs::read(p).unwrap())
                    .collect::<Vec<_>>(),
                before,
                "{stage}/{mutation}"
            );
        }
    }
}

fn transfer_handoff_adoption(shared: bool, early_adoption: bool) {
    use common::retained::{cross_receiver, transfer, transfer_request};
    eprintln!("retained transfer handoff: shared={shared}, early_adoption={early_adoption}");
    let mut f = observed("detached");
    f.json(&["start", &f.id]);
    let source_records = f.records.clone();
    if shared {
        f.records = source_records.parent().unwrap().to_path_buf();
    }
    let (other, to) = cross_receiver(&f, shared);
    f.records = source_records.clone();
    transfer(&f, &to, &transfer_request(&f, &to));
    f.json(&["done", &f.id, "transferred"]);
    f.json(&["park", &to, "succession"]);
    f.json(&["retire", "--successor", "fam", "--reason", "superseded"]);
    f.json(&["commit", "tasks/.config.toml", "-m", "retire sender"]);
    let second = common::TestEnv::new();
    let registry = second.home.path().join(".config/tasks/projects.toml");
    std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
    std::fs::copy(
        f.env.home.path().join(".config/tasks/projects.toml"),
        &registry,
    )
    .unwrap();
    let old = f.id.clone();
    f.json(&["rename", "sci", "sci1"]);
    f.id = format!("sci1-{}", old.split_once('-').unwrap().1);
    f.records = source_records.with_file_name("sci1");
    f.json(&["commit", "--project", "sci1"]);
    if early_adoption {
        second.json(&f.dir, &["rename", "sci", "sci1", "--adopt"]);
    }
    f.json(&["-C", other.to_str().unwrap(), "rename", "fam", "sci"]);
    f.json(&["-C", other.to_str().unwrap(), "commit", "--project", "sci"]);
    if !shared {
        f.json(&[
            "commit",
            "--project",
            "sci1",
            "tasks/.config.toml",
            "-m",
            "update successor",
        ]);
    }
    let current = format!("sci-{}", to.split_once('-').unwrap().1);
    // Refresh the receiver after prefix reuse: artifact-version tracing must
    // still follow its original sender, and new publications use the reused prefix.
    let saved = (f.dir.clone(), f.records.clone(), f.id.clone());
    let payload = f.dir.join("payload");
    f.dir = other.clone();
    f.records = if shared {
        source_records.clone()
    } else {
        other.clone()
    };
    f.id = current.clone();
    f.json(&["start", &f.id]);
    checkpoint(
        &f,
        &checkpoint_request(&f, 2, json!([declaration(&payload, "evidence")])),
    );
    f.json(&["park", &f.id, "succession complete"]);
    (f.dir, f.records, f.id) = saved;
    for id in [&old, &current] {
        assert_eq!(
            f.json(&["retained", "state", id])["complete"],
            true,
            "{shared}/{early_adoption}/{id}"
        );
    }
    f.env.check(&f.dir);
    f.env.check(&other);
    if !early_adoption {
        second.json(&f.dir, &["rename", "sci", "sci1", "--adopt"]);
    }
    second.json(&other, &["rename", "fam", "sci", "--adopt"]);
    for id in [&old, &current] {
        assert_eq!(
            second.json(&other, &["retained", "state", id])["complete"],
            true,
            "second/{shared}/{early_adoption}/{id}"
        );
    }
    second.check(&f.dir);
    second.check(&other);
}

#[test]
fn retention_transfer_handoff_separate_late() {
    transfer_handoff_adoption(false, false);
}

#[test]
fn retention_transfer_handoff_separate_early() {
    transfer_handoff_adoption(false, true);
}

#[test]
fn retention_transfer_handoff_shared_late() {
    transfer_handoff_adoption(true, false);
}

#[test]
fn retention_transfer_handoff_shared_early() {
    transfer_handoff_adoption(true, true);
}

fn checked_read_trace(f: &RetainedEnv) -> (std::process::Output, Vec<serde_json::Value>) {
    let trace = f.env.home.path().join("check-git-trace.jsonl");
    if trace.exists() {
        std::fs::remove_file(&trace).unwrap();
    }
    let out = f
        .cmd()
        .env("GIT_TRACE2_EVENT", &trace)
        .arg("check")
        .output()
        .unwrap();
    let events = std::fs::read_to_string(trace)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (out, events)
}
fn read_starts(events: &[serde_json::Value]) -> usize {
    let verbs = [
        "rev-parse",
        "show-ref",
        "merge-base",
        "ls-tree",
        "cat-file",
        "log",
        "symbolic-ref",
        "for-each-ref",
        "diff",
        "status",
        "ls-files",
        "rev-list",
        "check-ref-format",
    ];
    events
        .iter()
        .filter(|e| {
            e["event"] == "start"
                && e["argv"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|arg| verbs.iter().any(|verb| arg == verb))
        })
        .count()
}
fn assert_clean_check(out: &std::process::Output) {
    assert!(out.status.success(), "{out:?}");
    if !out.stdout.is_empty() {
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["errors"], json!([]), "{report}");
    }
}
#[test]
fn retention_rename_check_read_bound() {
    for layout in ["in-tree", "detached", "linked"] {
        let mut f = observed(layout);
        if layout == "in-tree" {
            common::retained::seed_historical_operation(
                &f,
                common::retained::HistoricalScenario::CheckpointCompleted,
            );
        } else {
            f.json(&["start", &f.id]);
            checkpoint(&f, &checkpoint_request(&f, 2, json!([])));
        }
        for _ in 0..5 {
            f.json(&["add", "Unrelated task"]);
        }
        f.json(&["park", &f.id, "before cutover"]);
        seed_rename(&mut f, "new");
        let (out, events) = checked_read_trace(&f);
        assert_clean_check(&out);
        let count = read_starts(&events);
        println!("VALIDATION_READ_COUNT layout={layout} count={count}");
        // N=103, B=10103: L=N+max(32,ceil(N/4))=135; fewer reads remain valid.
        assert!(
            count > 0 && count <= 135,
            "{layout}: {count} Git reads exceeds 135"
        );
    }
}
#[test]
fn retention_rename_check_rejects_corrupt_history_after_cached_pass() {
    let mut f = observed("in-tree");
    seed_rename(&mut f, "new");
    assert_clean_check(&checked_read_trace(&f).0);
    let request = std::fs::read_dir(f.records.join(format!("tasks/files/{}", f.id)))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .ends_with(".request.json")
        })
        .unwrap();
    std::fs::write(request, b"{}").unwrap();
    let (out, _) = checked_read_trace(&f);
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "retention_lineage")
    );
}
#[test]
fn retention_rename_check_peer_context() {
    use common::retained::{cross_receiver, transfer, transfer_request};
    use std::collections::BTreeMap;
    let mut f = observed("detached");
    f.json(&["start", &f.id]);
    let (other, to) = cross_receiver(&f, false);
    transfer(&f, &to, &transfer_request(&f, &to));
    f.json(&["park", &f.id, "rename"]);
    f.json(&["-C", other.to_str().unwrap(), "park", &to, "rename"]);
    let saved = (f.dir.clone(), f.records.clone(), f.id.clone());
    f.dir = other.clone();
    f.records = other;
    f.id = to;
    seed_rename(&mut f, "other");
    (f.dir, f.records, f.id) = saved;
    seed_rename(&mut f, "new");
    let (out, events) = checked_read_trace(&f);
    assert_clean_check(&out);
    let repositories: BTreeMap<String, String> = events
        .iter()
        .filter(|e| e["event"] == "def_repo")
        .map(|e| {
            (
                e["sid"].as_str().unwrap().into(),
                e["worktree"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert!(
        repositories
            .values()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            >= 2
    );
    let mut calls = BTreeMap::new();
    for event in events.iter().filter(|e| e["event"] == "start") {
        let args: Vec<String> = event["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let immutable = args.iter().any(|a| a == "ls-tree" || a == "log")
            || args.windows(2).any(|a| a == ["cat-file", "-s"]);
        if immutable {
            let repo = repositories
                .get(event["sid"].as_str().unwrap())
                .expect("Git read has a repository");
            *calls.entry((repo.clone(), args)).or_insert(0usize) += 1;
        }
    }
    assert!(!calls.is_empty());
    assert!(
        calls.values().all(|count| *count <= 1),
        "duplicate immutable queries: {calls:?}"
    );
}

#[test]
fn detached_rename_preserves_and_verifies_multipart_retained_manifests() {
    use common::retained::host;

    let env = common::TestEnv::new();
    let root = tempfile::tempdir().unwrap();
    let code = root.path().join("code");
    let records_root = root.path().join("records");
    for repo in [&code, &records_root] {
        std::fs::create_dir_all(repo).unwrap();
        git(repo, &["init", "-q", "-b", "main"]);
        common::git_fixture::assert_repo(env.home.path(), repo);
        std::fs::write(repo.join("README.md"), "Fixture\n").unwrap();
        git(repo, &["add", "README.md"]);
        git(repo, &["commit", "-qm", "seed"]);
    }
    env.json(
        &code,
        &[
            "init",
            "--prefix",
            "old",
            "--records",
            records_root.to_str().unwrap(),
        ],
    );
    let old_records = records_root.join("old");
    let config_path = old_records.join("tasks/.config.toml");
    let mut cfg: toml::Value =
        toml::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    cfg.as_table_mut()
        .unwrap()
        .insert("git".into(), toml::from_str("commit = true\n").unwrap());
    cfg.as_table_mut().unwrap().insert(
        "attachments".into(),
        toml::from_str("max_bytes = 2048\nmultipart_validators = []\n").unwrap(),
    );
    std::fs::write(&config_path, toml::to_string(&cfg).unwrap()).unwrap();
    git(&old_records, &["add", "."]);
    git(&old_records, &["commit", "-qm", "configure old project"]);

    let run_cmd = |args: &[&str]| {
        let mut c = env.cmd(&code);
        c.env("TASKS_SESSION", "retained-rename-multipart");
        c.args(args);
        c.output().unwrap()
    };
    let run_json = |args: &[&str]| -> serde_json::Value {
        let out = run_cmd(args);
        assert!(
            out.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };

    let old_id = run_json(&["add", "Multipart rename fixture"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let hex = old_id.split_once('-').unwrap().1.to_string();
    run_json(&["start", &old_id]);

    let container = code.join("multipart-container");
    std::fs::create_dir_all(&container).unwrap();
    for i in 0..42 {
        let rel = format!("member-{i:03}-payload.txt");
        let content = format!("payload-{i:03}");
        std::fs::write(container.join(&rel), content.as_bytes()).unwrap();
    }

    let pre_state = run_json(&["retained", "state", &old_id]);
    let req1 = json!({
        "version": 1,
        "operation_id": format!("{:032x}", 1u64),
        "host": host(),
        "inputs": [{"task": old_id, "basis": pre_state["basis"]}],
        "declarations": [declaration(&container, "scratch")],
    });
    let req1_path = root.path().join("cp1.json");
    std::fs::write(&req1_path, serde_json::to_vec(&req1).unwrap()).unwrap();
    let cp1 = run_json(&[
        "retained",
        "checkpoint",
        &old_id,
        "--request",
        req1_path.to_str().unwrap(),
    ]);
    assert_eq!(cp1["outcome"], "verified", "{cp1}");
    let manifest_sha = run_json(&["retained", "state", &old_id])["items"][0]["record"]["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let logical_name = format!("retained-manifest-{manifest_sha}.json");
    run_json(&["park", &old_id, "ready for rename"]);

    let old_files = old_records.join(format!("tasks/files/{old_id}"));
    assert!(!old_files.join(&logical_name).exists());
    assert!(
        old_files
            .join(format!("{logical_name}.catalog.json"))
            .is_file()
    );
    assert!(
        old_files
            .join(format!("{logical_name}.part-0001"))
            .is_file()
    );

    let cutover_out = common::git_fixture::command(env.home.path(), &old_records)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(cutover_out.status.success());
    let cutover_commit = String::from_utf8(cutover_out.stdout)
        .unwrap()
        .trim()
        .to_string();

    // Stop after `inventory` once so resume also exercises `lineage::check_staged` on multipart members.
    let mut stop_cmd = env.cmd(&code);
    stop_cmd
        .env("TASKS_SESSION", "retained-rename-multipart")
        .env("TASKS_RENAME_STOP_AFTER", "inventory")
        .args(["rename", "old", "new"]);
    let stopped = stop_cmd.output().unwrap();
    assert!(
        stopped.status.success(),
        "rename stop_after inventory failed: {}",
        String::from_utf8_lossy(&stopped.stderr)
    );

    // Finish `tasks rename old new` and verify pre-commit + post-commit checks.
    run_json(&["rename", "old", "new"]);
    let pre_commit_check = run_cmd(&["check"]);
    assert!(
        pre_commit_check.status.success(),
        "pre-commit check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&pre_commit_check.stdout),
        String::from_utf8_lossy(&pre_commit_check.stderr)
    );
    run_json(&["commit", "--project", "new"]);

    let new_id = format!("new-{hex}");
    let new_records = records_root.join("new");
    let new_files = new_records.join(format!("tasks/files/{new_id}"));
    assert!(!old_records.exists());
    assert!(!new_files.join(&logical_name).exists());
    assert!(
        new_files
            .join(format!("{logical_name}.catalog.json"))
            .is_file()
    );
    assert!(
        new_files
            .join(format!("{logical_name}.part-0001"))
            .is_file()
    );

    // 1. `tasks check` passes on renamed project `new` (`lineage::protected_bytes` and `check_protected_storage`).
    let post_commit_check = run_cmd(&["check"]);
    assert!(
        post_commit_check.status.success(),
        "post-commit check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&post_commit_check.stdout),
        String::from_utf8_lossy(&post_commit_check.stderr)
    );
    if !post_commit_check.stdout.is_empty() {
        let check_report: serde_json::Value =
            serde_json::from_slice(&post_commit_check.stdout).unwrap();
        assert_eq!(check_report["errors"], json!([]), "{check_report}");
        assert!(
            !check_report["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| {
                    let k = w["kind"].as_str().unwrap_or("");
                    k.starts_with("attachment_")
                        || k.starts_with("multipart_")
                        || k.starts_with("retention_")
                }),
            "{check_report}"
        );
    }

    // 2. `tasks retained state new-<hex>` reports `complete: true` and `verified`
    // (`basis::rebuild_multipart` resolves `old/tasks/files/old-<hex>/...` through `ReadContext`).
    let state_after_rename = run_json(&["retained", "state", &new_id]);
    assert_eq!(state_after_rename["complete"], true, "{state_after_rename}");
    assert_eq!(state_after_rename["task"], new_id);
    assert_eq!(
        state_after_rename["items"][0]["record"]["verification"],
        "verified"
    );
    assert_eq!(state_after_rename["items"][0]["record"]["state"], "kept");
    let historical = run_json(&["retained", "state", &new_id, "--at", &cutover_commit]);
    assert_eq!(historical["task"], old_id);
    assert_eq!(historical["complete"], true);

    // 3. Post-rename `tasks retained checkpoint new-<hex>` re-reads the moved multipart manifest
    // via `lineage::manifest_path` + `verify::read_record_manifest` without digest/cap failure
    // and reuses/updates custody cleanly.
    run_json(&["start", &new_id]);
    let cp2_basis = run_json(&["retained", "state", &new_id])["basis"].clone();
    let req2 = json!({
        "version": 1,
        "operation_id": format!("{:032x}", 2u64),
        "host": host(),
        "inputs": [{"task": new_id, "basis": cp2_basis}],
        "declarations": [],
    });
    let req2_path = root.path().join("cp2.json");
    std::fs::write(&req2_path, serde_json::to_vec(&req2).unwrap()).unwrap();
    let cp2 = run_json(&[
        "retained",
        "checkpoint",
        &new_id,
        "--request",
        req2_path.to_str().unwrap(),
    ]);
    assert_eq!(cp2["outcome"], "verified", "{cp2}");
    assert_eq!(cp2["counts"]["kept_verified"], 1, "{cp2}");
    run_json(&["park", &new_id, "after post-rename checkpoint"]);

    let state_after_cp2 = run_json(&["retained", "state", &new_id]);
    assert_eq!(state_after_cp2["complete"], true, "{state_after_cp2}");
    assert_eq!(
        state_after_cp2["items"][0]["record"]["manifest"],
        new_files.join(&logical_name).to_str().unwrap()
    );
    let shown = run_json(&["show", &new_id]);
    let multipart_decl_notes = shown["task"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| {
            n["text"]
                .as_str()
                .unwrap()
                .starts_with(&format!("multipart: {logical_name} "))
        })
        .count();
    assert_eq!(
        multipart_decl_notes, 1,
        "existing live multipart manifest must be reused without duplicate multipart declaration notes"
    );
    assert!(run_cmd(&["check"]).status.success());

    // 4. A corrupt `retention resolution:` note on disk blocks `tasks rename` via
    // `lineage::envelopes_complete` (both on a task with retained history and on a task whose
    // only retention note is the corrupt `retention resolution:`).
    let new_task_path = new_records.join(format!("tasks/{new_id}.md"));
    let clean_task_raw = std::fs::read_to_string(&new_task_path).unwrap();
    let mut corrupted_raw = clean_task_raw.clone();
    corrupted_raw
        .push_str("- 2026-11-17T00:00:00Z (fixture): retention resolution: {\"version\":1}\n");
    std::fs::write(&new_task_path, corrupted_raw).unwrap();
    git(&new_records, &["add", new_task_path.to_str().unwrap()]);
    git(
        &new_records,
        &["commit", "-qm", "seed corrupt retention resolution"],
    );

    let corrupt_state = run_json(&["retained", "state", &new_id]);
    assert_eq!(corrupt_state["complete"], false, "{corrupt_state}");

    let blocked_rename = run_cmd(&["rename", "new", "third"]);
    assert_eq!(blocked_rename.status.code(), Some(1), "{blocked_rename:?}");
    let blocked_err: serde_json::Value = serde_json::from_slice(&blocked_rename.stderr).unwrap();
    assert_eq!(
        blocked_err["error"]["kind"], "retained_input",
        "{blocked_err}"
    );
    assert!(
        blocked_err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("incomplete retention history cannot be renamed"),
        "{blocked_err}"
    );
    assert!(new_records.exists());
    assert!(!records_root.join("third").exists());

    // Also verify a fresh project whose ONLY retention note is a corrupt `retention resolution:`
    // is caught by `lineage::relevant` + `lineage::envelopes_complete` during `tasks rename`.
    let solo_code = root.path().join("solo");
    std::fs::create_dir_all(&solo_code).unwrap();
    git(&solo_code, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &solo_code);
    env.json(&solo_code, &["init", "--prefix", "sol"]);
    let solo_id = env.json(&solo_code, &["add", "Solo task"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let solo_task_path = solo_code.join(format!("tasks/{solo_id}.md"));
    let mut solo_raw = std::fs::read_to_string(&solo_task_path).unwrap();
    if !solo_raw.contains("\n## Notes\n") {
        solo_raw.push_str("\n## Notes\n\n");
    }
    solo_raw.push_str("- 2026-11-17T00:00:00Z (fixture): retention resolution: broken\n");
    std::fs::write(&solo_task_path, solo_raw).unwrap();
    git(&solo_code, &["add", "."]);
    git(
        &solo_code,
        &["commit", "-qm", "solo with corrupt resolution"],
    );

    let solo_rename = env
        .cmd(&solo_code)
        .args(["rename", "sol", "sox"])
        .output()
        .unwrap();
    assert_eq!(solo_rename.status.code(), Some(1), "{solo_rename:?}");
    let solo_err: serde_json::Value = serde_json::from_slice(&solo_rename.stderr).unwrap();
    assert_eq!(solo_err["error"]["kind"], "retained_input", "{solo_err}");
    assert!(
        solo_err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("incomplete retention history cannot be renamed"),
        "{solo_err}"
    );
}

/// Installs the candidate records hook (`tests/fixtures/records-pre-commit`) in the
/// detached records repository, with this test binary as the hook's `tasks`; returns the
/// repository root and the Trace2 file each hooked commit writes.
fn staged_hook(f: &RetainedEnv) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let root = f.records.parent().unwrap().to_path_buf();
    let hooks = f.dir.join("staged-hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/records-pre-commit"),
        &hook,
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bin = f.env.fake_bin().join("tasks");
    if !bin.exists() {
        std::os::unix::fs::symlink(assert_cmd::cargo::cargo_bin("tasks"), bin).unwrap();
    }
    git(
        &root,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    (root, f.dir.join("trace2.json"))
}

/// Commits the index of `root` through the hook; whether it was accepted, and whether
/// the hook ran the full staged audit (which materializes the tree with checkout-index).
fn hooked_commit(
    f: &RetainedEnv,
    root: &std::path::Path,
    trace: &std::path::Path,
) -> (bool, bool, String) {
    let _ = std::fs::remove_file(trace);
    let out = common::git_fixture::command(f.env.home.path(), root)
        .env("GIT_TRACE2_EVENT", trace)
        .args(["commit", "-qm", "staged"])
        .output()
        .unwrap();
    let full = std::fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .any(|event| {
            event["event"] == "start"
                && event["argv"]
                    .as_array()
                    .is_some_and(|argv| argv.iter().any(|a| a == "checkout-index"))
        });
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), full, report)
}

#[test]
fn retention_rename_staged_hook_judges_protected_history_as_staged() {
    let mut f = observed("detached");
    let (root, trace) = staged_hook(&f);
    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");
    let record = f.records.join(format!("tasks/{}.md", f.id));
    let rel = format!("new/tasks/{}.md", f.id);
    let original = std::fs::read_to_string(&record).unwrap();
    assert!(original.contains("): created\n"), "{original}");

    // A rewritten rename-source note is refused although the working copy is restored.
    std::fs::write(
        &record,
        original.replacen("): created\n", "): recreated\n", 1),
    )
    .unwrap();
    git(&root, &["add", &rel]);
    std::fs::write(&record, &original).unwrap();
    let (accepted, full, report) = hooked_commit(&f, &root, &trace);
    assert!(!accepted, "rewritten protected history was committed");
    assert!(full);
    assert!(report.contains("retention_lineage"), "{report}");
    git(&root, &["reset", "-q", "--hard"]);

    // Ordinary notes after the rename: the first takes the full audit (the rename commit
    // was checked before HEAD held the new project), the next the note route.
    for (note, expect_full) in [("first plain note", true), ("second plain note", false)] {
        let raw = std::fs::read_to_string(&record).unwrap();
        std::fs::write(
            &record,
            format!("{raw}- 2026-11-21T00:00:00Z (main): {note}\n"),
        )
        .unwrap();
        git(&root, &["add", &rel]);
        let (accepted, full, report) = hooked_commit(&f, &root, &trace);
        assert!(accepted, "{note} was refused: {report}");
        assert_eq!(full, expect_full, "{note}");
    }
}

#[test]
fn retention_rename_staged_check_batches_lineage_reads() {
    let mut f = observed("detached");
    // Add 30 additional tasks before rename so per-record git spawns would be unmistakable.
    for i in 1..=30usize {
        let id = format!("sci-{i:06x}");
        let body = format!(
            "---\nid: {id}\ntitle: Batch task {i}\nstatus: todo\npriority: 2\n\
             created: 2026-11-10T00:00:00Z\nupdated: 2026-11-10T00:00:00Z\n\
             depends: []\ntags: []\n---\n\n## Notes\n\n\
             - 2026-11-10T00:00:00Z (main): created\n"
        );
        std::fs::write(f.records.join(format!("tasks/{id}.md")), body).unwrap();
    }
    let root = f.records.parent().unwrap().to_path_buf();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "seed 30 tasks before rename"]);

    renamed_live(&mut f, "new");
    commit_rename(&f, "sci");

    let trace = f.dir.join("staged-batch-trace.jsonl");
    let state_dir = f.dir.join("isolated-state");
    let out = f
        .cmd()
        .env("XDG_STATE_HOME", &state_dir)
        .env("GIT_TRACE2_EVENT", &trace)
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "staged check failed: {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["errors"], json!([]), "{json}");

    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for line in std::fs::read_to_string(&trace).unwrap().lines() {
        let ev: serde_json::Value = serde_json::from_str(line).unwrap();
        if ev["event"] == "start" {
            let argv = ev["argv"].as_array().unwrap();
            let args: Vec<&str> = argv.iter().filter_map(|v| v.as_str()).collect();
            let mut i = 1;
            let mut cmd = Vec::new();
            while i < args.len() {
                if args[i] == "-C" {
                    i += 2;
                    continue;
                }
                if args[i] == "--literal-pathspecs" {
                    i += 1;
                    continue;
                }
                cmd.push(args[i]);
                i += 1;
            }
            if let Some(&sub) = cmd.first() {
                *counts.entry(sub.to_string()).or_default() += 1;
            }
        }
    }
    let ls_tree = counts.get("ls-tree").copied().unwrap_or(0);
    let cat_file = counts.get("cat-file").copied().unwrap_or(0);
    let merge_base = counts.get("merge-base").copied().unwrap_or(0);
    let log = counts.get("log").copied().unwrap_or(0);
    assert!(
        ls_tree <= 4,
        "expected batched tree reads (ls-tree <= 4), saw {ls_tree}: {counts:?}"
    );
    assert!(
        cat_file <= 5,
        "expected batched blob reads (cat-file <= 5), saw {cat_file}: {counts:?}"
    );
    assert!(
        merge_base <= 2,
        "expected first-parent ancestry index (merge-base <= 2), saw {merge_base}: {counts:?}"
    );
    assert!(
        log <= 3,
        "expected batched directory logs (log <= 3), saw {log}: {counts:?}"
    );

    // Tampering with a renamed task's staged history is still caught under batched reads.
    let target = f.records.join("tasks/new-000001.md");
    let orig = std::fs::read_to_string(&target).unwrap();
    std::fs::write(&target, orig.replacen("): created\n", "): tampered\n", 1)).unwrap();
    git(&root, &["add", "new/tasks/new-000001.md"]);
    let bad = f
        .cmd()
        .env("XDG_STATE_HOME", &state_dir)
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert!(
        !bad.status.success(),
        "tampered lineage must fail staged check"
    );
    let bad_json: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert!(
        bad_json["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "retention_lineage"),
        "expected retention_lineage error, got {bad_json}"
    );
}
