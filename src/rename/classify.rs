use super::snapshot::{FileState, RecordsDir, Snapshot};
use crate::error::Result;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    Fresh,
    ResumeFiles,
    ResumeRegistry,
    ResumeCleanup,
    Complete,
    Refuse(String),
}

/// Derive recovery from one observation; a verdict does not authorize writes.
pub fn classify(snap: &Snapshot) -> Result<Recovery> {
    if let Some(reason) = refusal(snap)? {
        return Ok(Recovery::Refuse(reason));
    }
    let invocation = &snap.invocation;
    if invocation.source == invocation.target {
        return Ok(Recovery::Refuse(format!(
            "source and target prefixes are both {:?}",
            invocation.source
        )));
    }
    let registry = &snap.registry;
    let registry_old = registry_old(snap);
    let registry_new = registry_new(snap);

    Ok(match &snap.inventory {
        None => {
            let prefix = snap.config.as_ref().map(|config| &config.prefix);
            if prefix == Some(&invocation.source) && registry_old {
                if snap.named.target != 0 {
                    return Ok(Recovery::Refuse(format!(
                        "{} destination task files with prefix {:?} already exist",
                        snap.named.target, invocation.target
                    )));
                }
                if snap.named.target_dirs != 0 {
                    return Ok(Recovery::Refuse(format!(
                        "R9: {} destination attachment directories with prefix {:?} already exist",
                        snap.named.target_dirs, invocation.target
                    )));
                }
                Recovery::Fresh
            } else if snap.named.source == 0 && prefix == Some(&invocation.target) && registry_new {
                Recovery::Complete
            } else {
                Recovery::Refuse(format!(
                    "no inventory and no settled state: config {prefix:?}, named {:?}, registry {registry:?}",
                    snap.named
                ))
            }
        }
        Some(inventory) => {
            let config = snap.config.as_ref().expect("R6 checked the config");
            let files_done = snap.entries.iter().all(|entry| {
                matches!(entry.source, FileState::Absent)
                    && matches!(entry.dest, FileState::Present(_))
                    && !entry.dirs.source
            });
            // The `records` stage sits between config and registry: before it (`Old`)
            // only the earlier stages resume, after it (`New`) only the later ones. An
            // inventory whose records do not move is always `Old` and keeps every stage.
            let moves = inventory.records_from.is_some();
            let before_move = !moves || snap.records == RecordsDir::Old;
            let after_move = !moves || snap.records == RecordsDir::New;
            if config.digest == inventory.config_from && registry_old && before_move {
                Recovery::ResumeFiles
            } else if files_done && config.digest == inventory.config_to && registry_old {
                Recovery::ResumeRegistry
            } else if files_done
                && config.digest == inventory.config_to
                && registry_new
                && after_move
            {
                Recovery::ResumeCleanup
            } else {
                Recovery::Refuse(format!(
                    "no resumable stage: files_done={files_done}, config digest {:?}, records {:?}, registry {registry:?}",
                    config.digest, snap.records
                ))
            }
        }
    })
}

/// The registry still in its pre-rename state: the source key names the identity, no
/// target key or alias, and for a detached inventory `[records]` pairs the source with
/// `records_from`.
pub(crate) fn registry_old(snap: &Snapshot) -> bool {
    let (invocation, registry) = (&snap.invocation, &snap.registry);
    registry.old_key.as_ref() == Some(&invocation.root)
        && registry.new_key.is_none()
        && registry.alias.is_none()
        && (!records_move(snap) || registry.records_old)
}

/// The registry after the `registry` stage: the target key names the identity, the source
/// is its alias, and for a detached inventory `[records]` pairs the target with
/// `records_to`.
pub(crate) fn registry_new(snap: &Snapshot) -> bool {
    let (invocation, registry) = (&snap.invocation, &snap.registry);
    registry.new_key.as_ref() == Some(&invocation.root)
        && registry.old_key.is_none()
        && registry.alias.as_ref() == Some(&invocation.target)
        && (!records_move(snap) || registry.records_new)
}

fn records_move(snap: &Snapshot) -> bool {
    snap.inventory
        .as_ref()
        .is_some_and(|inventory| inventory.records_from.is_some())
}

/// The two records directories a refusal names: the inventory's, or before one exists
/// the current directory and its sibling named for the target.
fn records_pair(snap: &Snapshot) -> Result<(PathBuf, PathBuf)> {
    let invocation = &snap.invocation;
    match snap.inventory.as_ref().and_then(|inventory| {
        inventory
            .records_from
            .clone()
            .zip(inventory.records_to.clone())
    }) {
        Some(pair) => Ok(pair),
        None => Ok((
            invocation.records.clone(),
            super::target_records_dir(&invocation.records, &invocation.target)?,
        )),
    }
}

fn refusal(snap: &Snapshot) -> Result<Option<String>> {
    if let Some(inventory) = &snap.inventory
        && (inventory.source != snap.invocation.source
            || inventory.target != snap.invocation.target
            || inventory.root != snap.invocation.root)
    {
        return Ok(Some(format!(
            "R1: inventory {} -> {} at {} disagrees with invocation {} -> {} at {}",
            inventory.source,
            inventory.target,
            inventory.root.display(),
            snap.invocation.source,
            snap.invocation.target,
            snap.invocation.root.display()
        )));
    }
    // Every other observation was read in a records directory that may not be the
    // project's, so where the records are comes first.
    match snap.records {
        RecordsDir::Old | RecordsDir::New => {}
        RecordsDir::Both => {
            let (old, new) = records_pair(snap)?;
            return Ok(Some(format!(
                "both {} and {} exist; remove the one that is not the renamed project",
                old.display(),
                new.display()
            )));
        }
        RecordsDir::Neither => {
            let (old, new) = records_pair(snap)?;
            return Ok(Some(format!(
                "neither {} nor {} exists",
                old.display(),
                new.display()
            )));
        }
    }
    // No rename of this host's moved the directory: another host renamed the project and
    // the sync delivered it under the new name. Taking that up is `--adopt`.
    if snap.inventory.is_none() && snap.records == RecordsDir::New {
        let (old, new) = records_pair(snap)?;
        let invocation = &snap.invocation;
        return Ok(Some(format!(
            "{} is gone and {} exists with no rename of this host's in progress: another \
             host renamed {} to {}; take it up with `tasks rename {} {} --adopt`",
            old.display(),
            new.display(),
            invocation.source,
            invocation.target,
            invocation.source,
            invocation.target
        )));
    }
    if let Some(inventory) = &snap.inventory {
        let baseline: BTreeMap<_, _> = inventory
            .entries
            .iter()
            .map(|entry| (&entry.hex, entry))
            .collect();
        let observed: BTreeMap<_, _> = snap
            .entries
            .iter()
            .map(|entry| (&entry.hex, entry))
            .collect();
        if baseline.len() != inventory.entries.len()
            || observed.len() != snap.entries.len()
            || !baseline.keys().eq(observed.keys())
        {
            return Ok(Some(
                "entry observations do not correspond one-to-one with the inventory baseline"
                    .into(),
            ));
        }
        for entry in &snap.entries {
            if let FileState::Present(digest) = &entry.source
                && digest != &baseline[&entry.hex].from
            {
                return Ok(Some(format!(
                    "R2: source {}-{} was edited since the inventory",
                    inventory.source, entry.hex
                )));
            }
        }
        for entry in &snap.entries {
            if let FileState::Present(digest) = &entry.dest
                && digest != &baseline[&entry.hex].to
            {
                return Ok(Some(format!(
                    "R3: destination {} conflicts with the inventory for source {}",
                    snap.invocation
                        .records
                        .join("tasks")
                        .join(format!("{}-{}.md", inventory.target, entry.hex))
                        .display(),
                    snap.invocation
                        .records
                        .join("tasks")
                        .join(format!("{}-{}.md", inventory.source, entry.hex))
                        .display()
                )));
            }
        }
        for entry in &snap.entries {
            if matches!(entry.source, FileState::Absent) && matches!(entry.dest, FileState::Absent)
            {
                return Ok(Some(format!(
                    "R4: task {} is missing from both source and destination",
                    entry.hex
                )));
            }
        }
        for entry in &snap.entries {
            let had = baseline[&entry.hex].attachments;
            let source = format!("tasks/files/{}-{}", inventory.source, entry.hex);
            let dest = format!("tasks/files/{}-{}", inventory.target, entry.hex);
            match (had, entry.dirs.source, entry.dirs.dest) {
                (true, true, true) | (false, _, true) => {
                    return Ok(Some(format!(
                        "R9: unexpected destination attachments {dest}"
                    )));
                }
                (true, false, false) => {
                    return Ok(Some(format!(
                        "R10: attachments of {}-{} are missing from both {source} and {dest}",
                        inventory.source, entry.hex
                    )));
                }
                (false, true, false) => {
                    return Ok(Some(format!(
                        "R11: source attachments {source} appeared after the inventory"
                    )));
                }
                _ => {}
            }
        }
        if !snap.strays.is_empty() {
            return Ok(Some(format!(
                "R5: task files outside the inventory: {:?}",
                snap.strays
            )));
        }
        if !snap.config.as_ref().is_some_and(|config| {
            config.digest == inventory.config_from || config.digest == inventory.config_to
        }) {
            return Ok(Some(
                "R6: config is absent or its digest matches neither inventory config digest".into(),
            ));
        }
    }
    if let (Some(old), Some(new)) = (&snap.registry.old_key, &snap.registry.new_key)
        && old != new
    {
        return Ok(Some(format!(
            "R7: old and new registry keys name different roots: {} and {}",
            old.display(),
            new.display()
        )));
    }
    if let Some(new) = &snap.registry.new_key
        && new != &snap.invocation.root
    {
        return Ok(Some(format!(
            "R8: new registry key names foreign root {} instead of {}",
            new.display(),
            snap.invocation.root.display()
        )));
    }
    if snap.registry.target_group {
        return Ok(Some(format!(
            "R12: target prefix {:?} is the name of a group; remove it with \
             `tasks group rm {}` first",
            snap.invocation.target, snap.invocation.target
        )));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rename::inventory::{Inventory, InventoryEntry};
    use crate::rename::snapshot::{
        AttachmentDirs, ConfigState, EntryState, FileState, Invocation, Named, RecordsDir,
        RegistryState, Snapshot,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    /// The classifier is fallible only for a records directory with no parent; the unit
    /// tests never build one, so they unwrap.
    fn classify(snap: &Snapshot) -> Recovery {
        super::classify(snap).unwrap()
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Verdict {
        Fresh,
        ResumeFiles,
        ResumeRegistry,
        ResumeCleanup,
        Complete,
        Refuse,
    }

    fn verdict(recovery: Recovery) -> Verdict {
        match recovery {
            Recovery::Fresh => Verdict::Fresh,
            Recovery::ResumeFiles => Verdict::ResumeFiles,
            Recovery::ResumeRegistry => Verdict::ResumeRegistry,
            Recovery::ResumeCleanup => Verdict::ResumeCleanup,
            Recovery::Complete => Verdict::Complete,
            Recovery::Refuse(reason) => {
                assert!(!reason.trim().is_empty());
                Verdict::Refuse
            }
        }
    }

    fn baseline(count: usize) -> Inventory {
        Inventory {
            source: "old".into(),
            target: "new".into(),
            root: "/project".into(),
            config_from: "config before".into(),
            config_to: "config after".into(),
            config_payload: None,
            predecessor_handoff: None,
            entries: (0..count)
                .map(|index| InventoryEntry {
                    hex: format!("{index:06x}"),
                    from: format!("before {index}"),
                    to: format!("after {index}"),
                    attachments: false,
                })
                .collect(),
            parks_store: None,
            store_to: None,
            records_from: None,
            records_to: None,
        }
    }

    fn inventory_only() -> Snapshot {
        let inventory = baseline(2);
        Snapshot {
            invocation: Invocation {
                source: inventory.source.clone(),
                target: inventory.target.clone(),
                root: inventory.root.clone(),
                records: inventory.root.clone(),
            },
            registry: RegistryState {
                old_key: Some(inventory.root.clone()),
                new_key: None,
                alias: None,
                target_group: false,
                records_old: true,
                records_new: true,
            },
            records: RecordsDir::Old,
            config: Some(ConfigState {
                prefix: inventory.source.clone(),
                digest: inventory.config_from.clone(),
            }),
            entries: inventory
                .entries
                .iter()
                .map(|entry| EntryState {
                    hex: entry.hex.clone(),
                    source: FileState::Present(entry.from.clone()),
                    dest: FileState::Absent,
                    dirs: AttachmentDirs::default(),
                })
                .collect(),
            inventory: Some(inventory),
            named: Named {
                source: 2,
                target: 0,
                target_dirs: 0,
            },
            strays: Vec::new(),
        }
    }

    /// `inventory_only` for a detached project: the identity stays `/project`, the records
    /// live in `/records/old` and move to `/records/new`.
    fn detached(mut snap: Snapshot) -> Snapshot {
        let inventory = snap.inventory.as_mut().unwrap();
        inventory.records_from = Some("/records/old".into());
        inventory.records_to = Some("/records/new".into());
        snap.invocation.records = "/records/old".into();
        snap
    }

    /// The registry after the `registry` stage: the target key, the alias and, for a
    /// detached project, the pairing of the target with the moved directory.
    fn registry_new() -> RegistryState {
        RegistryState {
            old_key: None,
            new_key: Some("/project".into()),
            alias: Some("new".into()),
            target_group: false,
            records_old: false,
            records_new: true,
        }
    }

    fn move_entry(snap: &mut Snapshot, index: usize) {
        snap.entries[index].source = FileState::Absent;
        snap.entries[index].dest =
            FileState::Present(snap.inventory.as_ref().unwrap().entries[index].to.clone());
    }

    #[test]
    fn every_phase_boundary_resumes_rather_than_refusing() {
        let mut snap = inventory_only();
        assert_eq!(classify(&snap), Recovery::ResumeFiles, "just after P2");
        move_entry(&mut snap, 0);
        assert_eq!(classify(&snap), Recovery::ResumeFiles, "partial file pass");
        move_entry(&mut snap, 1);
        assert_eq!(
            classify(&snap),
            Recovery::ResumeFiles,
            "files done before P4"
        );
        snap.config = Some(ConfigState {
            prefix: "new".into(),
            digest: "config after".into(),
        });
        assert_eq!(classify(&snap), Recovery::ResumeRegistry, "after P4");
        snap.registry = registry_new();
        assert_eq!(classify(&snap), Recovery::ResumeCleanup, "after P5");
        snap.inventory = None;
        snap.entries.clear();
        snap.named = Named {
            source: 0,
            target: 2,
            target_dirs: 0,
        };
        assert_eq!(classify(&snap), Recovery::Complete, "after P6");
        let mut empty = inventory_only();
        empty.entries.clear();
        empty.inventory.as_mut().unwrap().entries.clear();
        empty.named = Named::default();
        assert_eq!(
            classify(&empty),
            Recovery::ResumeFiles,
            "empty project after P2"
        );
        empty.inventory = None;
        assert_eq!(classify(&empty), Recovery::Fresh, "untouched empty project");
        let mut fresh = inventory_only();
        fresh.inventory = None;
        fresh.entries.clear();
        assert_eq!(classify(&fresh), Recovery::Fresh, "untouched project");
        let mut unpaired = inventory_only();
        unpaired.registry.records_old = false;
        assert_eq!(
            classify(&unpaired),
            Recovery::ResumeFiles,
            "an inventory without records_from never consults the pairing"
        );
    }

    #[test]
    fn every_boundary_of_a_detached_rename_resumes_including_the_records_move() {
        let mut snap = detached(inventory_only());
        assert_eq!(classify(&snap), Recovery::ResumeFiles, "just after P2");
        move_entry(&mut snap, 0);
        assert_eq!(classify(&snap), Recovery::ResumeFiles, "partial file pass");
        move_entry(&mut snap, 1);
        assert_eq!(classify(&snap), Recovery::ResumeFiles, "files done");
        snap.config = Some(ConfigState {
            prefix: "new".into(),
            digest: "config after".into(),
        });
        assert_eq!(
            classify(&snap),
            Recovery::ResumeRegistry,
            "after config, the records still at records_from"
        );
        let configured = snap.clone();
        snap.records = RecordsDir::New;
        snap.invocation.records = "/records/new".into();
        assert_eq!(
            classify(&snap),
            Recovery::ResumeRegistry,
            "after the records move, the registry still old"
        );
        let moved = snap.clone();
        snap.registry = registry_new();
        assert_eq!(classify(&snap), Recovery::ResumeCleanup, "after registry");
        let registered = snap.clone();

        let mut unmoved = configured.clone();
        unmoved.registry = registry_new();
        assert!(
            matches!(classify(&unmoved), Recovery::Refuse(_)),
            "the registry names the target while the records were never moved"
        );
        let mut early = moved.clone();
        early.config = Some(ConfigState {
            prefix: "old".into(),
            digest: "config before".into(),
        });
        assert!(
            matches!(classify(&early), Recovery::Refuse(_)),
            "records moved before the config was rewritten"
        );
        let mut stale_pairing = configured.clone();
        stale_pairing.registry.records_old = false;
        assert!(
            matches!(classify(&stale_pairing), Recovery::Refuse(_)),
            "registry key old but the pairing is not records_from"
        );
        let mut fresh_pairing = detached(inventory_only());
        fresh_pairing.registry.records_old = false;
        assert!(matches!(classify(&fresh_pairing), Recovery::Refuse(_)));
        let mut unpaired = registered.clone();
        unpaired.registry.records_new = false;
        assert!(
            matches!(classify(&unpaired), Recovery::Refuse(_)),
            "registry key new but the target is not paired with records_to"
        );
        for (state, word) in [(RecordsDir::Both, "both"), (RecordsDir::Neither, "neither")] {
            for base in [&configured, &moved, &registered] {
                let mut snap = base.clone();
                snap.records = state;
                let Recovery::Refuse(reason) = classify(&snap) else {
                    panic!("{state:?} must refuse: {snap:?}");
                };
                assert!(reason.starts_with(word), "{reason}");
                assert!(reason.contains("/records/old"), "{reason}");
                assert!(reason.contains("/records/new"), "{reason}");
            }
            let mut fresh = detached(inventory_only());
            fresh.inventory = None;
            fresh.entries.clear();
            assert_eq!(classify(&fresh), Recovery::Fresh, "untouched detached");
            fresh.records = state;
            let Recovery::Refuse(reason) = classify(&fresh) else {
                panic!("{state:?} must refuse a fresh rename");
            };
            assert!(reason.starts_with(word), "{reason}");
        }
        // Another host's rename, delivered by the sync: no inventory here, only the
        // directory under the target's name. That is `--adopt`, never a fresh rename.
        let mut delivered = detached(inventory_only());
        delivered.inventory = None;
        delivered.entries.clear();
        delivered.config = None;
        delivered.records = RecordsDir::New;
        let Recovery::Refuse(reason) = classify(&delivered) else {
            panic!("a delivered rename must refuse: {delivered:?}");
        };
        assert!(reason.contains("rename old new --adopt"), "{reason}");
    }

    #[test]
    fn each_refusal_fires_on_its_own_before_the_table() {
        for rule in 1..=12 {
            let mut snap = inventory_only();
            match rule {
                1 => snap.inventory.as_mut().unwrap().source = "other".into(),
                2 => snap.entries[0].source = FileState::Present("edited".into()),
                3 => snap.entries[0].dest = FileState::Present("conflict".into()),
                4 => snap.entries[0].source = FileState::Absent,
                5 => snap.strays.push("tasks/old-ffffff.md".into()),
                6 => snap.config.as_mut().unwrap().digest = "edited".into(),
                7 => {
                    snap.registry.old_key = Some("/foreign".into());
                    snap.registry.new_key = Some("/project".into());
                }
                8 => {
                    snap.registry.old_key = None;
                    snap.registry.new_key = Some("/foreign".into());
                }
                9 => snap.entries[0].dirs.dest = true,
                10 => snap.inventory.as_mut().unwrap().entries[0].attachments = true,
                11 => snap.entries[0].dirs.source = true,
                12 => snap.registry.target_group = true,
                _ => unreachable!(),
            }
            let Recovery::Refuse(reason) = classify(&snap) else {
                panic!("R{rule} did not refuse: {snap:?}");
            };
            assert!(reason.starts_with(&format!("R{rule}:")), "{reason}");
            if matches!(rule, 7 | 8 | 12) {
                snap.inventory = None;
                let Recovery::Refuse(reason) = classify(&snap) else {
                    panic!("R{rule} needs no inventory");
                };
                assert!(reason.starts_with(&format!("R{rule}:")), "{reason}");
            }
        }
    }

    #[test]
    fn entry_identity_is_matched_by_hex_and_bad_observation_shapes_refuse() {
        let mut snap = inventory_only();
        snap.entries.reverse();
        assert_eq!(classify(&snap), Recovery::ResumeFiles);
        let mut missing = snap.clone();
        missing.entries.pop();
        assert_eq!(verdict(classify(&missing)), Verdict::Refuse);
        let mut duplicate = snap.clone();
        duplicate.entries[1] = duplicate.entries[0].clone();
        assert_eq!(verdict(classify(&duplicate)), Verdict::Refuse);
        let mut duplicate_baseline = snap;
        let inv = duplicate_baseline.inventory.as_mut().unwrap();
        inv.entries[1] = inv.entries[0].clone();
        assert_eq!(verdict(classify(&duplicate_baseline)), Verdict::Refuse);
    }

    // Independent transcription of the recovery table: accumulate excluded states, then look up
    // the exact table row. This does not call any production recovery predicates.
    fn expected(snap: &Snapshot) -> Verdict {
        let invocation = &snap.invocation;
        let registry = &snap.registry;
        let two_roots = match (&registry.old_key, &registry.new_key) {
            (Some(old), Some(new)) => old != new,
            _ => false,
        };
        let foreign_target = match &registry.new_key {
            Some(root) => root != &invocation.root,
            None => false,
        };
        // A detached inventory (records_from set) also needs the registry's pairing to
        // name the records directory of the stage the keys are in.
        let detached = snap
            .inventory
            .as_ref()
            .is_some_and(|inv| inv.records_from.is_some());
        let registry_column = match (&registry.old_key, &registry.new_key, &registry.alias) {
            (Some(root), None, None)
                if root == &invocation.root && (!detached || registry.records_old) =>
            {
                1
            }
            (None, Some(root), Some(target))
                if root == &invocation.root
                    && target == &invocation.target
                    && (!detached || registry.records_new) =>
            {
                2
            }
            _ => 0,
        };
        let mut excluded = two_roots
            || foreign_target
            || registry.target_group
            || matches!(snap.records, RecordsDir::Both | RecordsDir::Neither);
        let mut done = true;
        let (has_inventory, config_column) = match &snap.inventory {
            Some(inv) => {
                excluded |= (&inv.source, &inv.target, &inv.root)
                    != (&invocation.source, &invocation.target, &invocation.root);
                excluded |= !snap.strays.is_empty();
                let observed: BTreeSet<_> = snap.entries.iter().map(|entry| &entry.hex).collect();
                let recorded: BTreeSet<_> = inv.entries.iter().map(|entry| &entry.hex).collect();
                excluded |= observed != recorded
                    || observed.len() != snap.entries.len()
                    || recorded.len() != inv.entries.len();
                for entry in &snap.entries {
                    let Some(record) = inv.entries.iter().find(|record| record.hex == entry.hex)
                    else {
                        excluded = true;
                        continue;
                    };
                    let source = match &entry.source {
                        FileState::Absent => 0,
                        FileState::Present(digest) if digest == &record.from => 1,
                        FileState::Present(_) => 2,
                    };
                    let dest = match &entry.dest {
                        FileState::Absent => 0,
                        FileState::Present(digest) if digest == &record.to => 1,
                        FileState::Present(_) => 2,
                    };
                    excluded |= !matches!((source, dest), (1, 0) | (1, 1) | (0, 1));
                    done &= (source, dest) == (0, 1);
                    let dirs = (record.attachments, entry.dirs.source, entry.dirs.dest);
                    excluded |= !matches!(
                        dirs,
                        (true, true, false) | (true, false, true) | (false, false, false)
                    );
                    done &= !entry.dirs.source;
                }
                let column = match &snap.config {
                    Some(config) if config.digest == inv.config_from => 1,
                    Some(config) if config.digest == inv.config_to => 2,
                    _ => 0,
                };
                excluded |= column == 0;
                (true, column)
            }
            None => (
                false,
                match &snap.config {
                    Some(config) if config.prefix == invocation.source => 1,
                    Some(config) if config.prefix == invocation.target => 2,
                    _ => 0,
                },
            ),
        };
        if excluded {
            return Verdict::Refuse;
        }
        // Stage order: files, config, records, registry. The records move sits between
        // the config and registry columns, so `Old` allows only the stages before it and
        // `New` only the stages after it.
        let moved = snap.records == RecordsDir::New;
        if !has_inventory && moved {
            return Verdict::Refuse;
        }
        match (has_inventory, config_column, registry_column) {
            (false, 1, 1) if snap.named.target == 0 && snap.named.target_dirs == 0 => {
                Verdict::Fresh
            }
            (true, 1, 1) if !detached || !moved => Verdict::ResumeFiles,
            (true, 2, 1) if done => Verdict::ResumeRegistry,
            (true, 2, 2) if done && (!detached || moved) => Verdict::ResumeCleanup,
            (false, 2, 2) if snap.named.source == 0 => Verdict::Complete,
            _ => Verdict::Refuse,
        }
    }

    /// The records dimension: `(records, records_old, records_new)`. An inventory without
    /// `records_from` always observes `Old` (snapshot.rs), so the in-tree case crosses
    /// every other dimension once; a detached inventory crosses all sixteen combinations.
    fn records_cases(detached: bool) -> Vec<(RecordsDir, bool, bool)> {
        if !detached {
            return vec![(RecordsDir::Old, true, true)];
        }
        let mut cases = Vec::new();
        for records in [
            RecordsDir::Old,
            RecordsDir::New,
            RecordsDir::Both,
            RecordsDir::Neither,
        ] {
            for records_old in [false, true] {
                for records_new in [false, true] {
                    cases.push((records, records_old, records_new));
                }
            }
        }
        cases
    }

    fn enumerate_snapshots(mut visit: impl FnMut(&Snapshot)) {
        let roots = [
            None,
            Some(PathBuf::from("/project")),
            Some(PathBuf::from("/foreign")),
        ];
        let aliases = [None, Some("new".to_string()), Some("other".to_string())];
        let configs: Vec<_> = std::iter::once(None)
            .chain(["old", "new", "other"].into_iter().flat_map(|prefix| {
                ["config before", "config after", "other"]
                    .into_iter()
                    .map(move |digest| {
                        Some(ConfigState {
                            prefix: prefix.into(),
                            digest: digest.into(),
                        })
                    })
            }))
            .collect();
        // The detached cases cross task counts 0 and 1 only: with two entries the sixteen
        // records cases would add 22,394,880 snapshots (~90 s in debug), and an entry's file states are
        // independent of where the records directory is.
        let shapes = (0..=2usize)
            .map(|count| (count, false))
            .chain((0..=1usize).map(|count| (count, true)));
        for (count, detached) in shapes {
            for encoded in 0..9usize.pow(count as u32) {
                for (records, records_old, records_new) in records_cases(detached) {
                    let inventory = baseline(count);
                    let mut snap = inventory_only();
                    let mut digits = encoded;
                    snap.entries = inventory
                        .entries
                        .iter()
                        .map(|record| {
                            let pair = digits % 9;
                            digits /= 9;
                            let source = match pair % 3 {
                                0 => FileState::Absent,
                                1 => FileState::Present(record.from.clone()),
                                _ => FileState::Present("edited".into()),
                            };
                            let dest = match pair / 3 {
                                0 => FileState::Absent,
                                1 => FileState::Present(record.to.clone()),
                                _ => FileState::Present("conflict".into()),
                            };
                            EntryState {
                                hex: record.hex.clone(),
                                source,
                                dest,
                                dirs: AttachmentDirs::default(),
                            }
                        })
                        .collect();
                    snap.records = records;
                    snap.invocation.records = match (detached, records) {
                        (false, _) => "/project".into(),
                        (true, RecordsDir::New) => "/records/new".into(),
                        (true, _) => "/records/old".into(),
                    };
                    for inventory_case in 0..8 {
                        snap.inventory = match inventory_case {
                            0 => None,
                            _ => {
                                let mut inv = inventory.clone();
                                if detached {
                                    inv.records_from = Some("/records/old".into());
                                    inv.records_to = Some("/records/new".into());
                                }
                                match inventory_case {
                                    2 => inv.source = "other".into(),
                                    3 => inv.target = "other".into(),
                                    4 => inv.root = "/foreign".into(),
                                    5 => {
                                        inv.entries.pop();
                                    }
                                    6 => inv.entries.push(InventoryEntry {
                                        hex: "ffffff".into(),
                                        from: "missing before".into(),
                                        to: "missing after".into(),
                                        attachments: false,
                                    }),
                                    7 => {
                                        if let Some(entry) = inv.entries.first_mut() {
                                            entry.hex = "ffffff".into();
                                        }
                                    }
                                    _ => {}
                                }
                                Some(inv)
                            }
                        };
                        for old in &roots {
                            for new in &roots {
                                for alias in &aliases {
                                    snap.registry = RegistryState {
                                        old_key: old.clone(),
                                        new_key: new.clone(),
                                        alias: alias.clone(),
                                        target_group: false,
                                        records_old,
                                        records_new,
                                    };
                                    for config in &configs {
                                        snap.config = config.clone();
                                        for source in 0..=1 {
                                            for target in 0..=1 {
                                                snap.named = Named {
                                                    source,
                                                    target,
                                                    target_dirs: 0,
                                                };
                                                for stray in [false, true] {
                                                    snap.strays.clear();
                                                    if stray {
                                                        snap.strays
                                                            .push("tasks/old-ffffff.md".into());
                                                    }
                                                    visit(&snap);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_attachment_directory_state_gets_the_verdict_the_spec_names() {
        let mut counts = BTreeMap::new();
        for files in 0..81usize {
            for dirs in 0..64usize {
                for stage in 0..2 {
                    let mut snap = inventory_only();
                    let (mut file_digits, mut dir_digits) = (files, dirs);
                    for index in 0..2 {
                        let record = snap.inventory.as_ref().unwrap().entries[index].clone();
                        let pair = file_digits % 9;
                        file_digits /= 9;
                        snap.entries[index].source = match pair % 3 {
                            0 => FileState::Absent,
                            1 => FileState::Present(record.from.clone()),
                            _ => FileState::Present("edited".into()),
                        };
                        snap.entries[index].dest = match pair / 3 {
                            0 => FileState::Absent,
                            1 => FileState::Present(record.to.clone()),
                            _ => FileState::Present("conflict".into()),
                        };
                        let bits = dir_digits % 8;
                        dir_digits /= 8;
                        snap.inventory.as_mut().unwrap().entries[index].attachments = bits & 1 != 0;
                        snap.entries[index].dirs = AttachmentDirs {
                            source: bits & 2 != 0,
                            dest: bits & 4 != 0,
                        };
                    }
                    if stage == 1 {
                        snap.config = Some(ConfigState {
                            prefix: "new".into(),
                            digest: "config after".into(),
                        });
                    }
                    let got = verdict(classify(&snap));
                    assert_eq!(got, expected(&snap), "snapshot {snap:?}");
                    *counts.entry(got).or_insert(0usize) += 1;
                }
            }
        }
        for verdict in [
            Verdict::ResumeFiles,
            Verdict::ResumeRegistry,
            Verdict::Refuse,
        ] {
            assert!(
                counts.contains_key(&verdict),
                "{verdict:?} unreached: {counts:?}"
            );
        }
        let mut fresh = inventory_only();
        fresh.inventory = None;
        fresh.entries.clear();
        assert_eq!(classify(&fresh), Recovery::Fresh);
        fresh.named.target_dirs = 1;
        let Recovery::Refuse(reason) = classify(&fresh) else {
            panic!("a destination attachment directory must refuse a fresh rename");
        };
        assert!(reason.starts_with("R9:"), "{reason}");
    }

    // 4,337,280 snapshots (1,572,480 in-tree, 2,764,800 detached) take ~17 s in a debug
    // build and floor every `cargo test` that includes them, so the inner loop skips this
    // one; `just test` and the pre-push gate run it with `--include-ignored`.
    #[test]
    #[ignore = "exhaustive: ~17 s in debug; the full suite runs it with --include-ignored"]
    fn every_enumerated_snapshot_gets_the_verdict_the_spec_names() {
        let started = std::time::Instant::now();
        let mut counts = BTreeMap::new();
        let mut detached = BTreeMap::new();
        enumerate_snapshots(|snap| {
            let got = verdict(classify(snap));
            let want = expected(snap);
            assert_eq!(got, want, "snapshot {snap:?}");
            *counts.entry(got).or_insert(0usize) += 1;
            if snap
                .inventory
                .as_ref()
                .is_some_and(|inv| inv.records_from.is_some())
            {
                *detached.entry((snap.records, got)).or_insert(0usize) += 1;
            }
        });
        for reached in [
            (RecordsDir::Old, Verdict::ResumeFiles),
            (RecordsDir::Old, Verdict::ResumeRegistry),
            (RecordsDir::New, Verdict::ResumeRegistry),
            (RecordsDir::New, Verdict::ResumeCleanup),
        ] {
            assert!(
                detached.contains_key(&reached),
                "detached {reached:?} unreached: {detached:?}"
            );
        }
        for unreachable in [
            (RecordsDir::Old, Verdict::ResumeCleanup),
            (RecordsDir::New, Verdict::ResumeFiles),
        ] {
            assert!(
                !detached.contains_key(&unreachable),
                "detached {unreachable:?} must refuse: {detached:?}"
            );
        }
        for verdict in [
            Verdict::Fresh,
            Verdict::ResumeFiles,
            Verdict::ResumeRegistry,
            Verdict::ResumeCleanup,
            Verdict::Complete,
            Verdict::Refuse,
        ] {
            assert!(
                counts.get(&verdict).copied().unwrap_or(0) > 0,
                "{verdict:?} unreached: {counts:?}"
            );
        }
        assert_eq!(counts.values().sum::<usize>(), 4_337_280);
        eprintln!("4,337,280 snapshots in {:?}: {counts:?}", started.elapsed());
    }
}
