use super::{basis, model::*, publish, reconcile, state, verify};
use crate::{
    error::Result,
    model::{Note, Task, TaskId},
    repo::Project,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

// Keep the caller's verified pairing throughout a proof walk, including adoption before
// this host has persisted the old-prefix alias. No registry state is changed here.
pub(super) struct Resolver<'a> {
    candidate: &'a Project,
}
impl<'a> Resolver<'a> {
    pub fn new(candidate: &'a Project) -> Self {
        Self { candidate }
    }
    pub fn task(&self, project: &Project, task: &str) -> Result<Project> {
        let id = TaskId::parse(task)?;
        if super::lineage::owns_task(project, &id)? {
            return Ok(project.clone());
        }
        if super::lineage::owns_task(self.candidate, &id)? {
            return Ok(self.candidate.clone());
        }
        let registry = crate::registry::Registry::load()?;
        let resolved = registry.canonical_id(&id);
        match crate::scope::open_registered(
            &registry,
            &resolved.prefix,
            crate::scope::Origin::Id(&id),
        ) {
            Ok(registered) => super::read::inherit(self.candidate, registered),
            Err(error) => {
                if let Some(peer) = successor_candidate(project, &registry, &id)? {
                    return Ok(peer);
                }
                if project.root != self.candidate.root
                    && let Some(peer) = successor_candidate(self.candidate, &registry, &id)?
                {
                    return Ok(peer);
                }
                Err(error)
            }
        }
    }
}
// Both steps may be synced before either is adopted. The verified predecessor
// candidate and the successor's reciprocal shared metadata establish that pairing
// without editing the host registry or weakening immutable-basis validation.
fn successor_candidate(
    predecessor: &Project,
    registry: &crate::registry::Registry,
    id: &TaskId,
) -> Result<Option<Project>> {
    let Some(successor) = predecessor
        .retired
        .as_ref()
        .and_then(|r| r.successor.as_deref())
    else {
        return Ok(None);
    };
    let former = registry.canonical_prefix(&id.prefix);
    let Some(root) = registry.project_root(former) else {
        return Ok(None);
    };
    let records = match registry.records_dir(former) {
        Some(records) => records
            .parent()
            .ok_or_else(|| invalid("successor records parent"))?
            .join(successor),
        None => root.to_path_buf(),
    };
    if !crate::scope::has_config(&records)? {
        return Ok(None);
    }
    let peer = super::read::inherit(predecessor, Project::open(&records)?)?;
    if peer.prefix != successor
        || !peer
            .predecessor
            .as_ref()
            .is_some_and(|p| p.prefix == predecessor.prefix && p.successor_alias == former)
    {
        return Ok(None);
    }
    if crate::rename::root_identity(&peer.root)? != crate::rename::root_identity(root)? {
        return Err(invalid(
            "successor handoff candidate disagrees with its registered checkout",
        ));
    }
    if !super::lineage::owns_task(&peer, id)? {
        return Err(invalid(
            "successor handoff candidate does not own the historical task",
        ));
    }
    Ok(Some(peer))
}

pub(crate) fn project_for(project: &Project, task: &str) -> Result<Project> {
    Resolver::new(project).task(project, task)
}

#[cfg(test)]
thread_local! { pub(crate) static HISTORY_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// Note histories proven during one walk, by the records directory and task they belong to.
#[derive(Default)]
pub(super) struct Proven(BTreeMap<(PathBuf, TaskId), Vec<Vec<Note>>>);
impl Proven {
    pub fn add(&mut self, records: &Path, task: Task) {
        self.0
            .entry((records.to_path_buf(), task.id))
            .or_default()
            .push(task.notes);
    }
    /// Whether an earlier proof already ran every check `task` needs. A note's checks read
    /// only the notes up to it, so a snapshot that is an exact prefix of a proven one adds
    /// none. A `reconcile_ready` note is the exception: its manifests are checked against
    /// the ledger of the whole snapshot, so a snapshot holding one is proven on its own.
    pub fn covers(&self, records: &Path, task: &Task) -> bool {
        self.0
            .get(&(records.to_path_buf(), task.id.clone()))
            .is_some_and(|proven| proven.iter().any(|notes| notes.starts_with(&task.notes)))
            && !task.notes.iter().any(|note| {
                note.text
                    .strip_prefix("retention operation: ")
                    .and_then(|raw| decode_operation(raw).ok())
                    .is_some_and(|note| matches!(note.outputs, PhaseOutputs::Ready(_)))
            })
    }
}

// Validate immutable metadata only; current payloads and working attachment files are irrelevant.
pub fn validate_history(
    project: &Project,
    pinned: &basis::PinnedTask,
    host: Option<&str>,
) -> Result<()> {
    super::test_observer::event("proof_history", &pinned.task.id.to_string())?;
    #[cfg(test)]
    HISTORY_CALLS.with(|calls| calls.set(calls.get() + 1));
    let resolver = Resolver::new(project);
    let mut pending = vec![(project.clone(), pinned.clone())];
    let mut seen = BTreeSet::new();
    let mut proven = Proven::default();
    let mut metrics = verify::Metrics::default();
    while let Some((project, pinned)) = pending.pop() {
        if !seen.insert((
            pinned.basis.project.clone(),
            pinned.basis.commit.clone(),
            pinned.basis.task_path.clone(),
            pinned.basis.retained_ref.clone(),
        )) || proven.covers(&project.records, &pinned.task)
        {
            continue;
        }
        super::recovery::operation_epochs(&project, &pinned.task)?;
        let mut requests = BTreeMap::new();
        for (index, entry) in pinned.task.notes.iter().enumerate() {
            if let Some(raw) = entry.text.strip_prefix("retention resolution: ")
                && let Ok(resolution) = decode_resolution(raw)
            {
                basis::verify_bad_source(
                    &project,
                    &pinned.task.id,
                    &pinned.task.notes,
                    index,
                    &resolution.bad,
                    &mut metrics.history_bytes_read,
                )?;
                continue;
            }
            let Some(raw) = entry.text.strip_prefix("retention operation: ") else {
                continue;
            };
            // Malformed envelopes remain scoped diagnostics in replay.
            let Ok(note) = decode_operation(raw) else {
                continue;
            };
            if let PhaseOutputs::Items(out) = &note.outputs {
                for relation in &out.resolutions {
                    basis::verify_bad_source(
                        &project,
                        &pinned.task.id,
                        &pinned.task.notes,
                        index,
                        &relation.bad,
                        &mut metrics.history_bytes_read,
                    )?;
                }
            }
            if host.is_some_and(|h| h != note.host) {
                continue;
            }
            let input = super::lineage::participant(&project, &note, &pinned.task.id)?;
            let original_id = TaskId::parse(&input.task)?;
            let publication = basis::publication_basis(
                &project,
                &pinned.task.id,
                &input.basis,
                &pinned.task.notes[..=index],
                &mut metrics.history_bytes_read,
            )?;
            let request = verify::artifact_with(
                &resolver,
                &project,
                &note
                    .request
                    .pinned(&original_id.to_string(), &publication)?,
                &mut metrics,
            )?;
            reconcile::validate_original(&request, &note)?;
            let key = (note.key.coordinator.clone(), note.key.operation_id.clone());
            if requests
                .insert(key, request.clone())
                .is_some_and(|old| old != request)
            {
                return Err(invalid(
                    "operation phases name different immutable requests",
                ));
            }
            for artifact in publish::observation_artifacts(&project, &pinned.task, &note)?
                .into_iter()
                .skip(1)
            {
                let artifact = artifact.pinned(&original_id.to_string(), &publication)?;
                let file = match &artifact {
                    ArtifactLocator::Directory { manifest, .. } => manifest.as_ref(),
                    _ => &artifact,
                };
                verify::artifact_with(&resolver, &project, file, &mut metrics)?;
            }
            for input in &note.input_bases {
                let p = resolver.task(&project, &input.task)?;
                let id = TaskId::parse(&input.task)?;
                if super::lineage::same(&project, &input.task, &pinned.task.id.to_string())? {
                    super::recovery::same_epoch(&p, &id, &input.basis, &publication)?;
                }
                let original = basis::read_exact(&p, &id, &input.basis)?;
                if super::lineage::same(&project, &input.task, &pinned.task.id.to_string())? {
                    if !pinned.task.notes[..index].starts_with(&original.task.notes) {
                        return Err(invalid(
                            "operation does not preserve its exact input history",
                        ));
                    }
                    basis::git_context(
                        &basis::context(&p, &id, &input.basis)?,
                        &[
                            "merge-base",
                            "--is-ancestor",
                            &input.basis.commit,
                            &publication.commit,
                        ],
                    )?;
                }
            }
            let publications = match &note.outputs {
                PhaseOutputs::Completed(out) => out.publications.clone(),
                PhaseOutputs::Reconciled(out) => out.ready_bases.clone(),
                PhaseOutputs::Sender(out) => vec![Publication {
                    task: note
                        .input_bases
                        .get(1)
                        .ok_or_else(|| invalid("release lacks receiver"))?
                        .task
                        .clone(),
                    phase: "receiver_published".into(),
                    basis: out.receiver_basis.clone(),
                }],
                _ => Vec::new(),
            };
            for publication in publications {
                if !note.input_bases.iter().any(|i| i.task == publication.task) {
                    return Err(invalid("publication names a foreign operation participant"));
                }
                let p = resolver.task(&project, &publication.task)?;
                let id = TaskId::parse(&publication.task)?;
                let target = basis::read_exact(&p, &id, &publication.basis)?;
                let replay = state::replay(&p, &target.task, &target.basis, host)?;
                let source = replay
                    .operations
                    .iter()
                    .rev()
                    .find(|o| o.note.key == note.key && o.note.phase == publication.phase)
                    .ok_or_else(|| invalid("publication lacks its exact valid operation phase"))?;
                let actual = basis::publication_basis(
                    &p,
                    &id,
                    &publication.basis,
                    &target.task.notes[..source.source.ordinal as usize],
                    &mut metrics.history_bytes_read,
                )?;
                if actual != publication.basis
                    || source.note.host != note.host
                    || source.note.input_bases != note.input_bases
                    || verify::artifact_with(
                        &resolver,
                        &p,
                        &source.note.request.pinned(&publication.task, &actual)?,
                        &mut metrics,
                    )? != request
                {
                    return Err(invalid(
                        "publication conflicts with its immutable operation binding",
                    ));
                }
                pending.push((p, target));
            }
        }
        proven.add(&project.records, pinned.task);
    }
    Ok(())
}
