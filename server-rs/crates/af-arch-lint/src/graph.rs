use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::adapter::{GraphEdge, GraphPayload};
use crate::glob::matches_any_node;
use crate::schema::{ArchViolation, GraphPolicy, RuleConfig};

pub fn evaluate_graph_rule(rule: &RuleConfig, payload: &GraphPayload) -> Vec<ArchViolation> {
    let Some(policy) = rule.graph_policy else {
        return Vec::new();
    };
    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut edge_info: BTreeMap<(String, String), &GraphEdge> = BTreeMap::new();

    for node in &payload.nodes {
        adj.entry(node.clone()).or_default();
    }
    for edge in &payload.edges {
        adj.entry(edge.from.clone())
            .or_default()
            .insert(edge.to.clone());
        adj.entry(edge.to.clone()).or_default();
        edge_info
            .entry((edge.from.clone(), edge.to.clone()))
            .or_insert(edge);
    }

    match policy {
        GraphPolicy::LayerDeny => evaluate_layer_deny(rule, &adj, &edge_info),
        GraphPolicy::NoCycles => evaluate_no_cycles(rule, &adj, &edge_info),
        GraphPolicy::AllowedEntries => evaluate_allowed_entries(rule, payload),
    }
}

fn evaluate_layer_deny(
    rule: &RuleConfig,
    adj: &BTreeMap<String, BTreeSet<String>>,
    edge_info: &BTreeMap<(String, String), &GraphEdge>,
) -> Vec<ArchViolation> {
    let mut out = Vec::new();
    let mut seen_pairs = BTreeSet::new();

    for (src, neighbors) in adj {
        if !matches_any_node(&rule.from_modules, src) {
            continue;
        }
        if !rule.transitive {
            for dst in neighbors {
                if matches_any_node(&rule.deny_targets, dst)
                    && seen_pairs.insert((src.clone(), dst.clone()))
                {
                    let (file, line) = edge_location(edge_info, src, dst);
                    out.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: file,
                        line,
                        fingerprint: format!("layer_deny:{src}->{dst}"),
                        message: format!("forbidden dependency edge '{src}' -> '{dst}'"),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
            continue;
        }

        let mut queue: VecDeque<String> = VecDeque::new();
        let mut parent: BTreeMap<String, String> = BTreeMap::new();
        let mut visited: BTreeSet<String> = BTreeSet::new();
        visited.insert(src.clone());

        for dst in neighbors {
            if visited.insert(dst.clone()) {
                parent.insert(dst.clone(), src.clone());
                queue.push_back(dst.clone());
            }
        }

        while let Some(curr) = queue.pop_front() {
            if matches_any_node(&rule.deny_targets, &curr)
                && seen_pairs.insert((src.clone(), curr.clone()))
            {
                let chain = reconstruct_path(src, &curr, &parent);
                let first_hop = chain.get(1).map(String::as_str).unwrap_or(&curr);
                let (file, line) = edge_location(edge_info, src, first_hop);
                let related_paths = collect_chain_edge_paths(&chain, false, edge_info);
                let chain_str = chain.join(" -> ");
                out.push(ArchViolation {
                    rule_id: rule.id.clone(),
                    mode: rule.mode,
                    path: file,
                    line,
                    fingerprint: format!("layer_deny:{src}->{curr}"),
                    message: format!("forbidden dependency path '{chain_str}'"),
                    baselined: false,
                    related_paths,
                });
                continue;
            }
            if let Some(nexts) = adj.get(&curr) {
                for nxt in nexts {
                    if visited.insert(nxt.clone()) {
                        parent.insert(nxt.clone(), curr.clone());
                        queue.push_back(nxt.clone());
                    }
                }
            }
        }
    }

    out.sort();
    out.dedup();
    out
}

fn evaluate_no_cycles(
    rule: &RuleConfig,
    adj: &BTreeMap<String, BTreeSet<String>>,
    edge_info: &BTreeMap<(String, String), &GraphEdge>,
) -> Vec<ArchViolation> {
    let sccs = tarjan_scc_iterative(adj);
    let mut seen_cycles: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();

    for scc in sccs {
        if scc.len() == 1 {
            let only = &scc[0];
            if adj.get(only).is_some_and(|n| n.contains(only)) {
                let fp = format!("cycle:{only}->{only}");
                if seen_cycles.insert(fp.clone()) {
                    let (file, line) = edge_location(edge_info, only, only);
                    out.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: file,
                        line,
                        fingerprint: fp,
                        message: format!("self-dependency cycle detected: {only} -> {only}"),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
            continue;
        }

        let scc_set: BTreeSet<&str> = scc.iter().map(String::as_str).collect();
        let start = scc.iter().min().cloned().unwrap_or_default();
        if let Some(cycle) = find_shortest_cycle_from(&start, adj, &scc_set) {
            let rotated = canonicalize_cycle(&cycle);
            let chain = rotated
                .iter()
                .chain(std::iter::once(&rotated[0]))
                .cloned()
                .collect::<Vec<_>>()
                .join("->");
            let fp = format!("cycle:{chain}");
            if seen_cycles.insert(fp.clone()) {
                let second = rotated.get(1).unwrap_or(&rotated[0]);
                let (file, line) = edge_location(edge_info, &rotated[0], second);
                let related_paths = collect_chain_edge_paths(&rotated, true, edge_info);
                out.push(ArchViolation {
                    rule_id: rule.id.clone(),
                    mode: rule.mode,
                    path: file,
                    line,
                    fingerprint: fp,
                    message: format!("dependency cycle detected: {}", chain.replace("->", " -> ")),
                    baselined: false,
                    related_paths,
                });
            }
        }
    }

    out.sort();
    out.dedup();
    out
}

fn evaluate_allowed_entries(rule: &RuleConfig, payload: &GraphPayload) -> Vec<ArchViolation> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();

    for edge in &payload.edges {
        if !matches_any_node(&rule.deny_targets, &edge.to) {
            continue;
        }
        if !rule.from_modules.is_empty() && !matches_any_node(&rule.from_modules, &edge.from) {
            continue;
        }
        if matches_any_node(&rule.allowed_entries, &edge.to) {
            continue;
        }
        let fp = format!("allowed_entries:{}->{}", edge.from, edge.to);
        if seen.insert(fp.clone()) {
            out.push(ArchViolation {
                rule_id: rule.id.clone(),
                mode: rule.mode,
                path: if edge.file.is_empty() {
                    edge.from.clone()
                } else {
                    edge.file.clone()
                },
                line: edge.line.max(1),
                fingerprint: fp,
                message: format!(
                    "import '{}' -> '{}' bypasses allowed public entrypoints",
                    edge.from, edge.to
                ),
                baselined: false,
                related_paths: Vec::new(),
            });
        }
    }

    out.sort();
    out.dedup();
    out
}

fn collect_chain_edge_paths(
    nodes: &[String],
    wrap_cycle: bool,
    edge_info: &BTreeMap<(String, String), &GraphEdge>,
) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for pair in nodes.windows(2) {
        let (file, _) = edge_location(edge_info, &pair[0], &pair[1]);
        if !file.is_empty() {
            paths.insert(file);
        }
    }
    if wrap_cycle && nodes.len() >= 2 {
        let last = &nodes[nodes.len() - 1];
        let first = &nodes[0];
        let (file, _) = edge_location(edge_info, last, first);
        if !file.is_empty() {
            paths.insert(file);
        }
    }
    paths.into_iter().collect()
}

fn edge_location(
    edge_info: &BTreeMap<(String, String), &GraphEdge>,
    from: &str,
    to: &str,
) -> (String, usize) {
    if let Some(edge) = edge_info.get(&(from.to_string(), to.to_string())) {
        let path = if edge.file.is_empty() {
            from.to_string()
        } else {
            edge.file.clone()
        };
        (path, edge.line.max(1))
    } else {
        (from.to_string(), 1)
    }
}

fn reconstruct_path(
    src: &str,
    dst: &str,
    parent: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut chain = vec![dst.to_string()];
    let mut curr = dst;
    while curr != src {
        let Some(prev) = parent.get(curr) else {
            break;
        };
        chain.push(prev.clone());
        curr = prev.as_str();
    }
    chain.reverse();
    chain
}

struct TarjanFrame {
    node: String,
    neighbors: Vec<String>,
    next_idx: usize,
}

fn tarjan_scc_iterative(adj: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    let mut index = 0usize;
    let mut indices: BTreeMap<String, usize> = BTreeMap::new();
    let mut lowlink: BTreeMap<String, usize> = BTreeMap::new();
    let mut tarjan_stack: Vec<String> = Vec::new();
    let mut on_stack: BTreeSet<String> = BTreeSet::new();
    let mut sccs: Vec<Vec<String>> = Vec::new();
    let mut call_stack: Vec<TarjanFrame> = Vec::new();

    let all_nodes: Vec<String> = adj.keys().cloned().collect();
    for start in all_nodes {
        if indices.contains_key(&start) {
            continue;
        }
        indices.insert(start.clone(), index);
        lowlink.insert(start.clone(), index);
        index += 1;
        tarjan_stack.push(start.clone());
        on_stack.insert(start.clone());
        let neighbors = adj
            .get(&start)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        call_stack.push(TarjanFrame {
            node: start,
            neighbors,
            next_idx: 0,
        });

        while let Some(frame) = call_stack.last_mut() {
            if frame.next_idx < frame.neighbors.len() {
                let w = frame.neighbors[frame.next_idx].clone();
                let v = frame.node.clone();
                frame.next_idx += 1;

                if !indices.contains_key(&w) {
                    indices.insert(w.clone(), index);
                    lowlink.insert(w.clone(), index);
                    index += 1;
                    tarjan_stack.push(w.clone());
                    on_stack.insert(w.clone());
                    let w_neighbors = adj
                        .get(&w)
                        .map(|s| s.iter().cloned().collect())
                        .unwrap_or_default();
                    call_stack.push(TarjanFrame {
                        node: w,
                        neighbors: w_neighbors,
                        next_idx: 0,
                    });
                } else if on_stack.contains(&w) {
                    let low_v = lowlink[&v];
                    let idx_w = indices[&w];
                    lowlink.insert(v, low_v.min(idx_w));
                }
            } else {
                let finished = call_stack.pop().expect("frame present");
                let v = finished.node;
                if lowlink[&v] == indices[&v] {
                    let mut scc = Vec::new();
                    while let Some(w) = tarjan_stack.pop() {
                        on_stack.remove(&w);
                        let done = w == v;
                        scc.push(w);
                        if done {
                            break;
                        }
                    }
                    scc.sort();
                    sccs.push(scc);
                }
                if let Some(parent) = call_stack.last() {
                    let low_parent = lowlink[&parent.node];
                    let low_child = lowlink[&v];
                    lowlink.insert(parent.node.clone(), low_parent.min(low_child));
                }
            }
        }
    }

    sccs.sort();
    sccs
}

fn find_shortest_cycle_from(
    start: &str,
    adj: &BTreeMap<String, BTreeSet<String>>,
    scc: &BTreeSet<&str>,
) -> Option<Vec<String>> {
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut visited: BTreeSet<String> = BTreeSet::new();

    if let Some(first_neighbors) = adj.get(start) {
        for nxt in first_neighbors {
            if !scc.contains(nxt.as_str()) {
                continue;
            }
            if nxt == start {
                return Some(vec![start.to_string()]);
            }
            if visited.insert(nxt.clone()) {
                parent.insert(nxt.clone(), start.to_string());
                queue.push_back(nxt.clone());
            }
        }
    }

    while let Some(curr) = queue.pop_front() {
        if let Some(neighbors) = adj.get(&curr) {
            for nxt in neighbors {
                if !scc.contains(nxt.as_str()) {
                    continue;
                }
                if nxt == start {
                    return Some(reconstruct_path(start, &curr, &parent));
                }
                if visited.insert(nxt.clone()) {
                    parent.insert(nxt.clone(), curr.clone());
                    queue.push_back(nxt.clone());
                }
            }
        }
    }
    None
}

fn canonicalize_cycle(cycle: &[String]) -> Vec<String> {
    if cycle.is_empty() {
        return Vec::new();
    }
    let min_idx = cycle
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.cmp(b))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let mut rotated = Vec::with_capacity(cycle.len());
    rotated.extend_from_slice(&cycle[min_idx..]);
    rotated.extend_from_slice(&cycle[..min_idx]);
    rotated
}
