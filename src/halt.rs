use crate::error::Result;
use crate::model::{Status, Task, TaskId};
use crate::registry::Registry;
use crate::repo::Project;
use crate::scope::{self, Origin};
use std::collections::HashSet;

pub struct HaltSnapshot {
    authority: Project,
    halts: Vec<Task>,
    allowed: HashSet<TaskId>,
}

pub fn snapshot(project: &Project, registry: &Registry, local: &[Task]) -> Result<HaltSnapshot> {
    authority_snapshot(project, registry, local, false)
}

/// Projection reads may use the captured scan when it came from the authoritative records.
pub(crate) fn observed(
    project: &Project,
    registry: &Registry,
    local: &[Task],
) -> Result<HaltSnapshot> {
    authority_snapshot(project, registry, local, true)
}

fn authority_snapshot(
    project: &Project,
    registry: &Registry,
    local: &[Task],
    captured: bool,
) -> Result<HaltSnapshot> {
    let authority = match registry.project_root(&project.prefix) {
        Some(_) => scope::open_registered(registry, &project.prefix, Origin::Prefix)?,
        None => project.clone(),
    };
    let authoritative;
    let records = if registry.project_root(&project.prefix).is_none()
        || (captured && authority.records == project.records)
    {
        local
    } else {
        authoritative = authority.scan_mixed()?.tasks;
        &authoritative
    };
    let mut halts: Vec<Task> = records
        .iter()
        .filter(|task| {
            task.id.prefix == project.prefix
                && task.tags.iter().any(|tag| tag == "halt")
                && task.status.is_open()
        })
        .cloned()
        .collect();
    halts.sort_by(|a, b| (a.priority, &a.id).cmp(&(b.priority, &b.id)));
    let mut allowed = HashSet::new();
    for halt in &halts {
        allowed.extend(reachable(halt, local, registry)?);
    }
    Ok(HaltSnapshot {
        authority,
        halts,
        allowed,
    })
}

impl HaltSnapshot {
    pub fn halts(&self) -> &[Task] {
        &self.halts
    }
    pub fn authority(&self) -> &Project {
        &self.authority
    }
    pub fn allows(&self, target: &Task) -> bool {
        target.status == Status::Doing
            || self.halts.is_empty()
            || self.allowed.contains(&target.id)
            || target.priority <= self.halts[0].priority
    }
    pub fn blocking(&self, target: &Task) -> Vec<&Task> {
        if self.allows(target) {
            return Vec::new();
        }
        self.halts
            .iter()
            .filter(|halt| halt.priority < target.priority)
            .collect()
    }
}

fn reachable(halt: &Task, local: &[Task], registry: &Registry) -> Result<HashSet<TaskId>> {
    let resolve = |id: &TaskId| {
        if id.prefix == halt.id.prefix {
            Ok(local.iter().find(|task| task.id == *id).cloned())
        } else {
            match crate::resolve::resolve_registered_canonical(registry, id) {
                Ok(task) => Ok(task),
                Err(crate::error::Error::UnsupportedRecordVersion { .. }) => Ok(None),
                Err(error) => Err(error),
            }
        }
    };
    // Queue entries are canonical; only stored dependency and moved_to pointers are raw.
    let mut pending = vec![halt.id.clone()];
    let mut visited = HashSet::new();
    let mut allowed = HashSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let first = if id == halt.id {
            Some(halt.clone())
        } else {
            resolve(&id)?
        };
        let Some(task) =
            crate::tombstone::follow(first, |raw| resolve(&registry.canonical_id(raw)))?
        else {
            continue;
        };
        if task.id.prefix != halt.id.prefix {
            continue;
        }
        allowed.insert(task.id.clone());
        pending.extend(task.depends.iter().map(|id| registry.canonical_id(id)));
        pending.extend(
            local
                .iter()
                .filter(|child| {
                    child
                        .parent
                        .as_ref()
                        .is_some_and(|parent| registry.canonical_id(parent) == task.id)
                })
                .map(|child| child.id.clone()),
        );
    }
    Ok(allowed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;
    use std::path::PathBuf;

    fn task(hex: &str) -> Task {
        Task {
            format: 1,
            open_decisions: Vec::new(),
            entries: Vec::new(),
            note_archives: Vec::new(),
            wake_on: Vec::new(),
            id: TaskId::parse(&format!("sci-{hex}")).unwrap(),
            title: hex.into(),
            long_title: None,
            tldr: None,
            status: Status::Todo,
            priority: 2,
            size: None,
            complexity: None,
            process: None,
            parallel: false,
            lane: false,
            reviewed: false,
            awaiting_user: false,
            reviewed_at: None,
            closed: None,
            needs: vec![],
            every: None,
            defer: None,
            owner: None,
            created: "2026-09-30T00:00:00Z".into(),
            updated: "2026-09-30T00:00:00Z".into(),
            started: None,
            completed: None,
            last_done: None,
            depends: vec![],
            related: vec![],
            follows: vec![],
            pieces: vec![],
            parent: None,
            tags: vec![],
            source: None,
            model: None,
            agent: None,
            origin: None,
            spec: None,
            plan: None,
            step: None,
            moved_to: None,
            moved_from: None,
            body: String::new(),
            refs: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn authority_root_dependencies_and_local_children_are_reachable() {
        let mut halt = task("000001");
        let mut child = task("000002");
        let dependency = task("000003");
        let mut stale_halt = halt.clone();
        halt.depends.push(dependency.id.clone());
        child.parent = Some(halt.id.clone());
        stale_halt.depends.clear();
        let ids = reachable(
            &halt,
            &[stale_halt, child.clone(), dependency.clone()],
            &Registry::default(),
        )
        .unwrap();
        assert!(ids.contains(&halt.id));
        assert!(ids.contains(&child.id));
        assert!(ids.contains(&dependency.id));
        let ids_without_local_halt = reachable(
            &halt,
            &[child.clone(), dependency.clone()],
            &Registry::default(),
        )
        .unwrap();
        assert!(ids_without_local_halt.contains(&dependency.id));
        assert!(ids_without_local_halt.contains(&child.id));
    }

    #[test]
    fn mixed_links_cross_two_generations_without_following_other_projects() {
        let mut halt = task("000001");
        let mut child = task("000002");
        let mut dependency = task("000003");
        let mut grandchild = task("000004");
        let foreign = TaskId::parse("fam-000001").unwrap();
        child.parent = Some(halt.id.clone());
        child.depends = vec![dependency.id.clone(), foreign.clone()];
        dependency.depends.push(halt.id.clone());
        grandchild.parent = Some(dependency.id.clone());
        halt.depends.push(foreign.clone());
        let ids = reachable(
            &halt,
            &[child.clone(), dependency.clone(), grandchild.clone()],
            &Registry::default(),
        )
        .unwrap();
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&grandchild.id));
        assert!(!ids.contains(&foreign));
    }

    #[test]
    fn every_open_halt_status_blocks_and_closed_statuses_do_not() {
        let project = Project {
            retention_reads: None,
            retention_lineage: Vec::new(),
            retention_recovery: None,
            root: PathBuf::new(),
            records: PathBuf::new(),
            kind: crate::repo::Kind::InTree,
            prefix: "sci".into(),
            color: None,
            profile: None,
            stage: None,
            shorthand: Vec::new(),
            identity: None,
            spec_dirs: vec![],
            plan_dirs: vec![],
            tags: crate::tags::Dictionary::load(None, "test").unwrap(),
            feedback: None,
            needs: crate::needs::Vocabulary::new(),
            attachments_max_bytes: crate::attachments::DEFAULT_MAX_BYTES,
            attachments_store: None,
            multipart: crate::multipart::MultipartConfig {
                max_bytes: 16_777_216,
                max_parts: 16,
                validators: None,
            },
            growth_warn_bytes: None,
            decay_enabled: true,
            retired: None,
            predecessor: None,
            checkout: PathBuf::new(),
            worktree: None,
            content: None,
            commit_records: false,
        };
        let target = task("000002");
        for status in Status::ALL {
            let mut halt = task("000001");
            halt.status = status;
            halt.priority = 0;
            halt.tags.push("halt".into());
            let view = snapshot(&project, &Registry::default(), &[halt, target.clone()]).unwrap();
            assert_eq!(view.allows(&target), !status.is_open(), "{status:?}");
        }
    }

    #[test]
    fn local_priority_parent_and_dependency_edits_make_work_eligible() {
        let project = Project {
            retention_reads: None,
            retention_lineage: Vec::new(),
            retention_recovery: None,
            root: PathBuf::new(),
            records: PathBuf::new(),
            kind: crate::repo::Kind::InTree,
            prefix: "sci".into(),
            color: None,
            profile: None,
            stage: None,
            shorthand: Vec::new(),
            identity: None,
            spec_dirs: vec![],
            plan_dirs: vec![],
            tags: crate::tags::Dictionary::load(None, "test").unwrap(),
            feedback: None,
            needs: crate::needs::Vocabulary::new(),
            attachments_max_bytes: crate::attachments::DEFAULT_MAX_BYTES,
            attachments_store: None,
            multipart: crate::multipart::MultipartConfig {
                max_bytes: 16_777_216,
                max_parts: 16,
                validators: None,
            },
            growth_warn_bytes: None,
            decay_enabled: true,
            retired: None,
            predecessor: None,
            checkout: PathBuf::new(),
            worktree: None,
            content: None,
            commit_records: false,
        };
        let mut halt = task("000001");
        halt.priority = 0;
        halt.tags.push("halt".into());
        let mut target = task("000002");
        let registry = Registry::default();
        let allowed = |halt: &Task, target: &Task| {
            snapshot(&project, &registry, &[halt.clone(), target.clone()])
                .unwrap()
                .allows(target)
        };
        assert!(!allowed(&halt, &target));
        target.priority = 0;
        assert!(allowed(&halt, &target));
        target.priority = 2;
        target.parent = Some(halt.id.clone());
        assert!(allowed(&halt, &target));
        target.parent = None;
        halt.depends.push(target.id.clone());
        assert!(allowed(&halt, &target));
    }
}
