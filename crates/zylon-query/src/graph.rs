use std::{
    collections::{HashSet, VecDeque},
    io,
};

use zylon_index::{IndexKey, IndexManager};
use zylon_storage::{Document, DocumentSource, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraversalDirection {
    Out,
    In,
    Both,
}

impl TraversalDirection {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "out" => Some(Self::Out),
            "in" => Some(Self::In),
            "both" => Some(Self::Both),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GraphTraversal {
    pub start_id: String,
    pub direction: TraversalDirection,
    pub edge_types: Option<HashSet<String>>,
    pub max_depth: usize,
    pub min_weight: Option<f64>,
    pub active_at_ms: Option<i64>,
}

impl GraphTraversal {
    pub fn new(start_id: impl Into<String>) -> Self {
        Self {
            start_id: start_id.into(),
            direction: TraversalDirection::Out,
            edge_types: None,
            max_depth: 2,
            min_weight: None,
            active_at_ms: None,
        }
    }

    pub fn direction(mut self, direction: TraversalDirection) -> Self {
        self.direction = direction;
        self
    }

    pub fn edge_types<I, S>(mut self, types: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.edge_types = Some(types.into_iter().map(Into::into).collect());
        self
    }

    pub fn max_depth(mut self, depth: usize) -> Self {
        self.max_depth = depth;
        self
    }

    pub fn min_weight(mut self, weight: f64) -> Self {
        self.min_weight = Some(weight);
        self
    }

    pub fn active_at_ms(mut self, ts_ms: i64) -> Self {
        self.active_at_ms = Some(ts_ms);
        self
    }

    /// Traverse edges in `edge_collection` starting from `start_id` using BFS with cycle detection.
    pub fn execute<C: DocumentSource>(
        &self,
        edge_collection: &C,
        edge_indexes: Option<&IndexManager>,
    ) -> io::Result<TraversalResult> {
        let mut visited_nodes: HashSet<String> = HashSet::new();
        let mut visited_edges: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        let mut discovered_nodes: Vec<String> = Vec::new();
        let mut edges: Vec<Document> = Vec::new();

        visited_nodes.insert(self.start_id.clone());
        queue.push_back((self.start_id.clone(), 0));

        // Pre-load all edges once only if we lack adjacency indexes on `from`/`to`.
        let fallback_edges: Option<Vec<Document>> = if has_adj_index(edge_indexes, self.direction) {
            None
        } else {
            Some(edge_collection.all_docs()?)
        };

        while let Some((node_id, depth)) = queue.pop_front() {
            if depth >= self.max_depth {
                continue;
            }
            let candidates =
                fetch_incident_edges(&node_id, self.direction, edge_collection, edge_indexes, fallback_edges.as_deref())?;

            for edge in candidates {
                if !self.edge_matches(&edge) {
                    continue;
                }
                let Some(from) = edge.get("from").and_then(Value::as_str) else {
                    continue;
                };
                let Some(to) = edge.get("to").and_then(Value::as_str) else {
                    continue;
                };

                let neighbor = match self.direction {
                    TraversalDirection::Out if from == node_id => to,
                    TraversalDirection::In if to == node_id => from,
                    TraversalDirection::Both if from == node_id => to,
                    TraversalDirection::Both if to == node_id => from,
                    _ => continue,
                };

                if let Some(eid) = edge.id() {
                    if visited_edges.insert(eid.to_string()) {
                        edges.push(edge.clone());
                    }
                } else {
                    edges.push(edge.clone());
                }

                if visited_nodes.insert(neighbor.to_string()) {
                    discovered_nodes.push(neighbor.to_string());
                    queue.push_back((neighbor.to_string(), depth + 1));
                }
            }
        }

        Ok(TraversalResult {
            start_id: self.start_id.clone(),
            node_ids: discovered_nodes,
            edges,
        })
    }

    fn edge_matches(&self, edge: &Document) -> bool {
        if edge.get("supersededBy").is_some_and(|v| !v.is_null()) {
            return false;
        }
        if let Some(types) = &self.edge_types {
            let Some(ty) = edge.get("type").and_then(Value::as_str) else {
                return false;
            };
            if !types.contains(ty) {
                return false;
            }
        }
        if let Some(min_w) = self.min_weight {
            let w = edge.get("weight").and_then(Value::as_f64).unwrap_or(1.0);
            if w < min_w {
                return false;
            }
        }
        if let Some(now) = self.active_at_ms {
            if let Some(vf) = edge.get("validFrom").and_then(Value::as_i64) {
                if now < vf {
                    return false;
                }
            }
            if let Some(vt) = edge.get("validTo").and_then(Value::as_i64) {
                if now > vt {
                    return false;
                }
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraversalResult {
    pub start_id: String,
    pub node_ids: Vec<String>,
    pub edges: Vec<Document>,
}

fn has_adj_index(indexes: Option<&IndexManager>, dir: TraversalDirection) -> bool {
    let Some(mgr) = indexes else {
        return false;
    };
    let has_field = |f: &str| {
        mgr.list_indexes()
            .into_iter()
            .any(|def| def.fields.first().map(String::as_str) == Some(f))
    };
    match dir {
        TraversalDirection::Out => has_field("from"),
        TraversalDirection::In => has_field("to"),
        TraversalDirection::Both => has_field("from") && has_field("to"),
    }
}

fn fetch_incident_edges<C: DocumentSource>(
    node_id: &str,
    dir: TraversalDirection,
    edge_collection: &C,
    edge_indexes: Option<&IndexManager>,
    fallback: Option<&[Document]>,
) -> io::Result<Vec<Document>> {
    if let Some(all) = fallback {
        return Ok(all.to_vec());
    }
    let mgr = edge_indexes.expect("checked in has_adj_index");
    let mut ids: HashSet<String> = HashSet::new();
    let key = IndexKey::String(node_id.to_string());

    let mut lookup_field = |field: &str| {
        for def in mgr.list_indexes() {
            if def.fields.first().map(String::as_str) == Some(field) {
                if let Ok(found) = mgr.lookup(&def.name, &key) {
                    ids.extend(found);
                }
            }
        }
    };

    match dir {
        TraversalDirection::Out => lookup_field("from"),
        TraversalDirection::In => lookup_field("to"),
        TraversalDirection::Both => {
            lookup_field("from");
            lookup_field("to");
        }
    }

    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    Ok(edge_collection
        .get_many_docs(&id_refs)?
        .into_iter()
        .flatten()
        .collect())
}
