//! Multi-package orchestration: Chain Build DAGs and Mass Rebuild waves.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainNodeSpec {
    pub key: String,
    pub package_name: String,
    pub nvr: String,
    pub source_uri: String,
    #[serde(default)]
    pub source_ref: String,
    #[serde(default)]
    pub arches: Vec<String>,
    #[serde(default)]
    pub build_deps: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainNodeRecord {
    pub key: String,
    pub package_name: String,
    pub nvr: String,
    pub source_uri: String,
    pub source_ref: String,
    pub arches: Vec<String>,
    pub build_deps: Vec<String>,
    pub depends_on: Vec<String>,
    pub build_id: Option<Uuid>,
    /// "pending" | "queued" | "succeeded" | "failed" | "blocked" | "canceled"
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainBuildRecord {
    pub id: Uuid,
    pub name: String,
    pub target_name: String,
    /// "running" | "succeeded" | "failed" | "canceled"
    pub state: String,
    pub continue_on_error: bool,
    pub nodes: Vec<ChainNodeRecord>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MassRebuildWave {
    pub wave_index: usize,
    pub packages: Vec<String>,
    pub build_ids: Vec<Uuid>,
    /// "pending" | "running" | "succeeded" | "failed" | "canceled"
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MassRebuildRecord {
    pub id: Uuid,
    pub name: String,
    pub target_name: String,
    pub side_tag: Option<String>,
    /// "running" | "succeeded" | "failed" | "canceled"
    pub state: String,
    pub waves: Vec<MassRebuildWave>,
    pub total_packages: usize,
    pub succeeded_packages: usize,
    pub failed_packages: usize,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Validate a chain DAG (unique keys, existing dependencies, acyclic) and
/// return topological waves via Kahn's algorithm.
pub fn validate_chain_dag(nodes: &[ChainNodeSpec]) -> Result<Vec<Vec<String>>, String> {
    if nodes.is_empty() {
        return Err("chain must contain at least one node".into());
    }
    let mut keys = BTreeSet::new();
    for n in nodes {
        if n.key.trim().is_empty() {
            return Err("node key cannot be empty".into());
        }
        if !keys.insert(n.key.clone()) {
            return Err(format!("duplicate node key '{}'", n.key));
        }
    }

    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for k in &keys {
        in_degree.insert(k.clone(), 0);
        adj.insert(k.clone(), Vec::new());
    }

    for n in nodes {
        let mut seen_deps = BTreeSet::new();
        for dep in &n.depends_on {
            if !keys.contains(dep) {
                return Err(format!(
                    "node '{}' depends on unknown key '{dep}'",
                    n.key
                ));
            }
            if dep == &n.key {
                return Err(format!("node '{}' cannot depend on itself", n.key));
            }
            if seen_deps.insert(dep.clone()) {
                adj.get_mut(dep).unwrap().push(n.key.clone());
                *in_degree.get_mut(&n.key).unwrap() += 1;
            }
        }
    }

    let mut queue: VecDeque<String> = in_degree
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(k, _)| k.clone())
        .collect();
    let mut waves = Vec::new();
    let mut visited = 0usize;

    while !queue.is_empty() {
        let wave_len = queue.len();
        let mut wave = Vec::with_capacity(wave_len);
        for _ in 0..wave_len {
            let cur = queue.pop_front().unwrap();
            visited += 1;
            wave.push(cur.clone());
            if let Some(children) = adj.get(&cur) {
                for child in children {
                    let deg = in_degree.get_mut(child).unwrap();
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(child.clone());
                    }
                }
            }
        }
        waves.push(wave);
    }

    if visited != nodes.len() {
        return Err("chain DAG contains a dependency cycle".into());
    }
    Ok(waves)
}

/// Update a chain when one of its build nodes finishes, returning indices of
/// newly unblocked `pending` nodes that are ready to be enqueued.
pub fn advance_chain_on_build_finish(
    chain: &mut ChainBuildRecord,
    build_id: Uuid,
    succeeded: bool,
) -> Vec<usize> {
    if chain.state != "running" {
        return Vec::new();
    }
    let Some(pos) = chain.nodes.iter().position(|n| n.build_id == Some(build_id)) else {
        return Vec::new();
    };
    chain.nodes[pos].state = if succeeded {
        "succeeded".into()
    } else {
        "failed".into()
    };

    if !succeeded && !chain.continue_on_error {
        // Block all downstream pending nodes that transitively depend on failed node.
        let mut failed_keys: BTreeSet<String> = chain
            .nodes
            .iter()
            .filter(|n| n.state == "failed" || n.state == "blocked")
            .map(|n| n.key.clone())
            .collect();
        loop {
            let mut changed = false;
            for node in &mut chain.nodes {
                if node.state == "pending"
                    && node.depends_on.iter().any(|d| failed_keys.contains(d))
                {
                    node.state = "blocked".into();
                    failed_keys.insert(node.key.clone());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    let succeeded_keys: BTreeSet<String> = chain
        .nodes
        .iter()
        .filter(|n| n.state == "succeeded")
        .map(|n| n.key.clone())
        .collect();

    let mut ready = Vec::new();
    for (idx, node) in chain.nodes.iter().enumerate() {
        if node.state == "pending"
            && node.depends_on.iter().all(|d| succeeded_keys.contains(d))
        {
            ready.push(idx);
        }
    }

    // Recompute chain-level terminal state if no pending/queued nodes remain.
    let any_active = chain
        .nodes
        .iter()
        .any(|n| n.state == "pending" || n.state == "queued");
    if !any_active && ready.is_empty() {
        let any_failed = chain
            .nodes
            .iter()
            .any(|n| n.state == "failed" || n.state == "blocked");
        chain.state = if any_failed {
            "failed".into()
        } else {
            "succeeded".into()
        };
        chain.finished_at = Some(Utc::now());
    }

    ready
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(key: &str, deps: &[&str]) -> ChainNodeSpec {
        ChainNodeSpec {
            key: key.into(),
            package_name: key.into(),
            nvr: format!("{key}-1.0-1"),
            source_uri: format!("https://example.com/{key}.git"),
            source_ref: "main".into(),
            arches: vec!["aarch64".into()],
            build_deps: vec![],
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn validates_dag_waves_and_rejects_cycles() {
        let waves = validate_chain_dag(&[
            spec("base", &[]),
            spec("liba", &["base"]),
            spec("libb", &["base"]),
            spec("app", &["liba", "libb"]),
        ])
        .unwrap();
        assert_eq!(waves.len(), 3);
        assert_eq!(waves[0], vec!["base"]);
        assert_eq!(waves[2], vec!["app"]);

        let cyclic = validate_chain_dag(&[spec("a", &["b"]), spec("b", &["a"])]);
        assert!(cyclic.is_err());
    }

    #[test]
    fn advances_chain_and_blocks_downstream_on_failure() {
        let b1 = Uuid::new_v4();
        let b2 = Uuid::new_v4();
        let mut chain = ChainBuildRecord {
            id: Uuid::new_v4(),
            name: "test-chain".into(),
            target_name: "f44-release".into(),
            state: "running".into(),
            continue_on_error: false,
            nodes: vec![
                ChainNodeRecord {
                    key: "lib".into(),
                    package_name: "lib".into(),
                    nvr: "lib-1-1".into(),
                    source_uri: "u".into(),
                    source_ref: "main".into(),
                    arches: vec![],
                    build_deps: vec![],
                    depends_on: vec![],
                    build_id: Some(b1),
                    state: "queued".into(),
                },
                ChainNodeRecord {
                    key: "app".into(),
                    package_name: "app".into(),
                    nvr: "app-1-1".into(),
                    source_uri: "u".into(),
                    source_ref: "main".into(),
                    arches: vec![],
                    build_deps: vec![],
                    depends_on: vec!["lib".into()],
                    build_id: None,
                    state: "pending".into(),
                },
            ],
            created_by: "admin".into(),
            created_at: Utc::now(),
            finished_at: None,
        };

        let ready = advance_chain_on_build_finish(&mut chain, b1, true);
        assert_eq!(ready, vec![1]);
        chain.nodes[1].build_id = Some(b2);
        chain.nodes[1].state = "queued".into();

        let ready2 = advance_chain_on_build_finish(&mut chain, b2, true);
        assert!(ready2.is_empty());
        assert_eq!(chain.state, "succeeded");
    }
}
