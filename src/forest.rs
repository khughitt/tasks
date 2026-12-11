//! Exact-membership forests indexed by the input's rank.

use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::model::{Task, TaskId};
use crate::registry::Registry;

#[derive(Clone)]
pub(crate) struct ParentKey {
    pub(crate) id: TaskId,
    pub(crate) parent: Option<TaskId>,
}

#[derive(Default)]
pub(crate) struct Forest {
    pub(crate) roots: Vec<usize>,
    pub(crate) children: Vec<Vec<usize>>,
}

pub(crate) fn parent_keys<'a>(
    tasks: impl IntoIterator<Item = &'a Task>,
    registry: &Registry,
) -> Result<Vec<ParentKey>> {
    let mut seen = HashSet::new();
    tasks
        .into_iter()
        .map(|task| {
            let id = registry.canonical_id(&task.id);
            if !seen.insert(id.clone()) {
                return Err(Error::Validation(format!(
                    "duplicate canonical task ID {id} in forest selection"
                )));
            }
            Ok(ParentKey {
                id,
                parent: task
                    .parent
                    .as_ref()
                    .map(|parent| registry.canonical_id(parent)),
            })
        })
        .collect()
}

pub(crate) fn exact_forest(keys: &[ParentKey]) -> Forest {
    let ranks: HashMap<_, _> = keys
        .iter()
        .enumerate()
        .map(|(rank, key)| (&key.id, rank))
        .collect();
    let mut adjacency = vec![Vec::new(); keys.len()];
    let mut natural_roots = Vec::new();
    for (rank, key) in keys.iter().enumerate() {
        let parent = key
            .parent
            .as_ref()
            .filter(|parent| parent.prefix == key.id.prefix && **parent != key.id);
        if let Some(&parent) = parent.and_then(|id| ranks.get(id)) {
            adjacency[parent].push(rank);
        } else {
            natural_roots.push(rank);
        }
    }

    let mut forest = Forest {
        roots: Vec::new(),
        children: vec![Vec::new(); keys.len()],
    };
    let mut visited = vec![false; keys.len()];
    let mut pending: Vec<(Option<usize>, usize)> = Vec::new();
    // Natural roots first, then the lowest-ranked unvisited row of cyclic components.
    for root in natural_roots.into_iter().chain(0..keys.len()) {
        pending.push((None, root));
        while let Some((parent, rank)) = pending.pop() {
            if std::mem::replace(&mut visited[rank], true) {
                continue;
            }
            if let Some(parent) = parent {
                forest.children[parent].push(rank);
            } else {
                forest.roots.push(rank);
            }
            pending.extend(
                adjacency[rank]
                    .iter()
                    .rev()
                    .map(|&child| (Some(rank), child)),
            );
        }
    }
    forest.roots.sort_unstable();
    forest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, parent: Option<&str>) -> ParentKey {
        ParentKey {
            id: TaskId::parse(id).unwrap(),
            parent: parent.map(|id| TaskId::parse(id).unwrap()),
        }
    }

    #[test]
    fn keeps_only_selected_same_project_direct_edges_in_rank_order() {
        let forest = exact_forest(&[
            key("aa-000003", Some("aa-000002")),
            key("aa-000005", Some("aa-000001")),
            key("aa-000001", None),
            key("aa-000004", Some("aa-000001")),
            key("bb-000006", Some("aa-000001")),
            key("aa-000007", Some("aa-000007")),
        ]);
        assert_eq!(forest.roots, [0, 2, 4, 5]);
        assert_eq!(
            forest.children,
            [vec![], vec![], vec![1, 3], vec![], vec![], vec![]]
        );
        let empty = exact_forest(&[]);
        assert!(empty.roots.is_empty() && empty.children.is_empty());
    }

    #[test]
    fn promotes_lowest_ranked_unvisited_row_even_below_a_cycle() {
        let forest = exact_forest(&[
            key("aa-000003", Some("aa-000002")),
            key("aa-000001", Some("aa-000002")),
            key("aa-000004", Some("aa-000003")),
            key("aa-000002", Some("aa-000001")),
            key("aa-000005", None),
        ]);
        assert_eq!(forest.roots, [0, 1, 4]);
        assert_eq!(forest.children, [vec![2], vec![3], vec![], vec![], vec![]]);
    }
}
