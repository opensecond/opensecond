// License: PolyForm-Noncommercial-1.0.0

//! Pure symmetric cycle detection for `depends_on` / `blocks` relations and deterministic
//! topological DAG ordering for finish-line child rows.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::types::{ChildWorkItem, RelationEdge, RelationKind, WorkRefusal, WorkStatus};

/// Normalizes a `depends_on` or `blocks` edge to `(dependent, prerequisite)`.
const fn normalize_dependency_edge(from: i64, to: i64, kind: RelationKind) -> Option<(i64, i64)> {
    match kind {
        RelationKind::DependsOn => Some((from, to)),
        RelationKind::Blocks => Some((to, from)),
        RelationKind::RegressionOf | RelationKind::Duplicates | RelationKind::RelatesTo => None,
    }
}

/// Validates that adding `(new_from, new_to, kind)` does not self-link or introduce a cycle across
/// `depends_on` and `blocks` edges (treated symmetrically: `a blocks b` equals `b depends_on a`).
///
/// # Errors
///
/// Returns [`WorkRefusal::SelfRelation`] when `new_from == new_to`, or
/// [`WorkRefusal::RelationCycle`] when adding a `blocks` or `depends_on` edge would create a cycle.
pub fn validate_relation_acyclic(
    existing_edges: &[RelationEdge],
    new_from: i64,
    new_to: i64,
    kind: RelationKind,
) -> Result<(), WorkRefusal> {
    if new_from == new_to {
        return Err(WorkRefusal::SelfRelation {
            thread_id: new_from,
        });
    }
    if !kind.requires_acyclicity() {
        return Ok(());
    }

    let Some((dependent, prerequisite)) = normalize_dependency_edge(new_from, new_to, kind) else {
        return Ok(());
    };

    let mut adjacency: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for edge in existing_edges {
        if let Some((u, v)) =
            normalize_dependency_edge(edge.from_thread_id, edge.to_thread_id, edge.kind)
        {
            adjacency.entry(u).or_default().insert(v);
        }
    }

    let mut queue = VecDeque::from([prerequisite]);
    let mut visited = BTreeSet::from([prerequisite]);

    while let Some(current) = queue.pop_front() {
        if current == dependent {
            return Err(WorkRefusal::RelationCycle {
                from: new_from,
                to: new_to,
                kind,
            });
        }
        if let Some(nexts) = adjacency.get(&current) {
            for &next in nexts {
                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }
    }

    Ok(())
}

/// Deterministic tie-breaking rank for finish-line ordering:
/// `Done -> InReview -> Working -> Todo -> Backlog -> Canceled`.
#[must_use]
pub const fn finish_line_stage_rank(stage: WorkStatus) -> u8 {
    match stage {
        WorkStatus::Done => 0,
        WorkStatus::InReview => 1,
        WorkStatus::Working => 2,
        WorkStatus::Todo => 3,
        WorkStatus::Backlog => 4,
        WorkStatus::Canceled => 5,
    }
}

/// Sorts finish-line child items topologically by their `depends_on_child_ids` edges, breaking ties
/// deterministically by `(finish_line_stage_rank(stage), thread_id)`.
#[must_use]
pub fn sort_finish_line_children(children: &[ChildWorkItem]) -> Vec<ChildWorkItem> {
    sort_finish_line_children_with_relations(children, &[])
}

/// Sorts finish-line child items topologically using both `depends_on_child_ids` and explicit
/// sibling `depends_on` / `blocks` relation edges, breaking ties deterministically by
/// `(finish_line_stage_rank(stage), thread_id)`.
///
/// External IDs and self-edges are ignored. If corrupted input contains a cycle, remaining items
/// are appended in deterministic `(stage_rank, thread_id)` order without panicking or dropping any
/// child.
#[must_use]
pub fn sort_finish_line_children_with_relations(
    children: &[ChildWorkItem],
    relations: &[RelationEdge],
) -> Vec<ChildWorkItem> {
    let mut by_id: BTreeMap<i64, &ChildWorkItem> = BTreeMap::new();
    for child in children {
        by_id.insert(child.thread_id, child);
    }

    // Directed ordering edges stored as `(prerequisite, dependent)` so prerequisite appears first.
    let mut edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    for (&child_id, child) in &by_id {
        for &dep_id in &child.depends_on_child_ids {
            if dep_id != child_id && by_id.contains_key(&dep_id) {
                edges.insert((dep_id, child_id));
            }
        }
    }
    for rel in relations {
        if let Some((dependent, prerequisite)) =
            normalize_dependency_edge(rel.from_thread_id, rel.to_thread_id, rel.kind)
            && dependent != prerequisite
            && by_id.contains_key(&dependent)
            && by_id.contains_key(&prerequisite)
        {
            edges.insert((prerequisite, dependent));
        }
    }

    let mut outgoing: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut indegree: BTreeMap<i64, usize> = by_id.keys().map(|&id| (id, 0)).collect();
    for (prereq, dependent) in edges {
        outgoing.entry(prereq).or_default().push(dependent);
        if let Some(count) = indegree.get_mut(&dependent) {
            *count += 1;
        }
    }

    let mut ready: BTreeSet<(u8, i64)> = BTreeSet::new();
    for (&id, &deg) in &indegree {
        if deg == 0
            && let Some(child) = by_id.get(&id)
        {
            ready.insert((finish_line_stage_rank(child.stage), id));
        }
    }

    let mut ordered = Vec::with_capacity(by_id.len());
    let mut emitted = BTreeSet::new();

    while let Some((_, id)) = ready.pop_first() {
        if !emitted.insert(id) {
            continue;
        }
        if let Some(child) = by_id.get(&id) {
            ordered.push((*child).clone());
        }
        if let Some(dependents) = outgoing.get(&id) {
            for &dep in dependents {
                if let Some(count) = indegree.get_mut(&dep) {
                    *count = count.saturating_sub(1);
                    if *count == 0
                        && !emitted.contains(&dep)
                        && let Some(child) = by_id.get(&dep)
                    {
                        ready.insert((finish_line_stage_rank(child.stage), dep));
                    }
                }
            }
        }
    }

    if ordered.len() < by_id.len() {
        let mut remaining: Vec<(u8, i64)> = by_id
            .iter()
            .filter(|(id, _)| !emitted.contains(id))
            .map(|(&id, child)| (finish_line_stage_rank(child.stage), id))
            .collect();
        remaining.sort_unstable();
        for (_, id) in remaining {
            if let Some(child) = by_id.get(&id) {
                ordered.push((*child).clone());
            }
        }
    }

    ordered
}
