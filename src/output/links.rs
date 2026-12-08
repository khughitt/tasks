//! The exact forest of targets already resolved for a show view.

use std::collections::HashMap;

use crate::error::Result;
use crate::forest::{Forest, ParentKey, exact_forest};
use crate::model::{Status, TaskId};
use crate::registry::Registry;

use super::{DepInfo, LinkWeight, Related, ShowFields};

#[derive(Default)]
pub(crate) struct LinkView {
    pub(crate) rows: Vec<LinkRow>,
    pub(crate) forest: Forest,
}

pub(crate) struct LinkRow {
    key: ParentKey,
    id: String,
    canonical_spelling: Option<String>,
    pub(crate) title: String,
    pub(crate) status: Option<Status>,
    pub(crate) updated: Option<String>,
    pub(crate) weight: Option<LinkWeight>,
    pub(crate) roles: Vec<&'static str>,
    pub(crate) open_prerequisites: Option<usize>,
}

impl LinkRow {
    pub(crate) fn project(&self) -> &str {
        &self.key.id.prefix
    }

    pub(crate) fn display_id(&self) -> &str {
        self.canonical_spelling.as_deref().unwrap_or(&self.id)
    }

    fn unresolved(id: &str, canonical: &str) -> Result<Self> {
        Ok(Self {
            key: ParentKey {
                id: TaskId::parse(canonical)?,
                parent: None,
            },
            id: id.to_owned(),
            canonical_spelling: (id != canonical).then(|| canonical.to_owned()),
            title: "(unresolved)".into(),
            status: None,
            updated: None,
            weight: None,
            roles: vec![],
            open_prerequisites: None,
        })
    }

    fn dependency(row: &DepInfo) -> Result<Self> {
        let mut target = Self::unresolved(&row.id, &row.canonical_id)?;
        target.key.parent = row.canonical_parent.clone();
        if let Some(title) = &row.title {
            target.title = title.clone();
        }
        target.status = row.status;
        target.updated = row.updated.clone();
        target.weight = row.weight;
        Ok(target)
    }

    fn related(row: &Related, registry: &Registry) -> Result<Self> {
        Ok(Self {
            key: ParentKey {
                id: registry.canonical_id(&TaskId::parse(&row.id)?),
                parent: row.canonical_parent.clone(),
            },
            id: row.id.clone(),
            canonical_spelling: None,
            title: row.title.clone(),
            status: Some(row.status),
            updated: Some(row.updated.clone()),
            weight: Some(row.weight),
            roles: vec![],
            open_prerequisites: None,
        })
    }
}

impl LinkView {
    pub(crate) fn of(fields: &ShowFields, registry: &Registry) -> Result<Self> {
        let focal = registry.canonical_id(&fields.task.id);
        let mut rows: Vec<LinkRow> = Vec::new();
        let mut positions = HashMap::<TaskId, usize>::new();
        let mut add = |role: &'static str, mut target: LinkRow| {
            if target.key.id == focal {
                return;
            }
            if let Some(&rank) = positions.get(&target.key.id) {
                let current = &mut rows[rank];
                if current.status.is_none() && target.status.is_some() {
                    target.roles = std::mem::take(&mut current.roles);
                    *current = target;
                }
                if role != "related"
                    && !current.roles.contains(&role)
                    && !(role == "depends on" && current.roles.contains(&"piece"))
                {
                    current.roles.push(role);
                }
            } else {
                positions.insert(target.key.id.clone(), rows.len());
                target.roles.push(role);
                rows.push(target);
            }
        };

        // First occurrence in this precedence order fixes a target's rank.
        if let Some(parent) = &fields.parent {
            add("parent", LinkRow::related(parent, registry)?);
        } else if let Some(parent) = &fields.unresolved_parent {
            let id = fields
                .task
                .parent
                .as_ref()
                .map_or_else(|| parent.clone(), ToString::to_string);
            add("parent", LinkRow::unresolved(&id, parent)?);
        }
        for row in fields.depends_on.iter().filter(|row| row.piece) {
            add("piece", LinkRow::dependency(row)?);
        }
        for row in fields.depends_on.iter().filter(|row| !row.piece) {
            add("depends on", LinkRow::dependency(row)?);
        }
        for row in &fields.dependents {
            add("dependent", LinkRow::related(row, registry)?);
        }
        for row in &fields.wake_targets {
            add("wake on", LinkRow::dependency(row)?);
        }
        for row in &fields.follows_tasks {
            add("follows", LinkRow::dependency(row)?);
        }
        for row in &fields.followed_by {
            add("followed by", LinkRow::related(row, registry)?);
        }
        for row in &fields.children {
            add("child", LinkRow::related(row, registry)?);
        }
        if let Some(row) = &fields.source_task {
            add("source", LinkRow::dependency(row)?);
        }
        for row in &fields.related_to {
            add("related", LinkRow::dependency(row)?);
        }
        let keys: Vec<_> = rows.iter().map(|row| row.key.clone()).collect();
        Ok(Self {
            rows,
            forest: exact_forest(&keys),
        })
    }
}
