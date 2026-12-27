use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::{Map, Value};

use super::trim_js;

const TYPE_ONLY_SCOPE: &str = "@types/";

pub(super) struct CargoShipment {
    pub(super) packages: Vec<Value>,
    pub(super) programs: BTreeSet<String>,
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

fn is_normal_dependency(dep: &Value) -> bool {
    list(dep, "dep_kinds")
        .iter()
        .any(|kind| kind.get("kind").is_none_or(Value::is_null))
}

pub(super) fn cargo_shipment(
    metadata: &Value,
    binaries: &BTreeSet<&str>,
) -> Result<CargoShipment, String> {
    let resolve = metadata
        .get("resolve")
        .filter(|resolve| resolve.is_object())
        .ok_or("cargo metadata JSON must contain a resolve graph")?;
    let packages: BTreeMap<&str, &Value> = list(metadata, "packages")
        .iter()
        .filter_map(|package| Some((text(package, "id")?, package)))
        .collect();
    let dependencies: BTreeMap<&str, &[Value]> = list(resolve, "nodes")
        .iter()
        .filter_map(|node| Some((text(node, "id")?, list(node, "deps"))))
        .collect();

    let mut programs = BTreeSet::new();
    let mut reached = BTreeSet::new();
    let mut pending = Vec::new();
    for member in list(metadata, "workspace_members")
        .iter()
        .filter_map(Value::as_str)
    {
        let Some(package) = packages.get(member) else {
            continue;
        };
        for target in list(package, "targets") {
            let is_binary = list(target, "kind")
                .iter()
                .any(|kind| kind.as_str() == Some("bin"));
            let Some(name) = text(target, "name") else {
                continue;
            };
            if is_binary && binaries.contains(name) {
                programs.insert(name.to_string());
                if reached.insert(member) {
                    pending.push(member);
                }
            }
        }
    }
    while let Some(id) = pending.pop() {
        for dep in dependencies.get(id).copied().unwrap_or_default() {
            let Some(next) = text(dep, "pkg") else {
                continue;
            };
            if is_normal_dependency(dep) && reached.insert(next) {
                pending.push(next);
            }
        }
    }

    Ok(CargoShipment {
        packages: reached
            .into_iter()
            .filter_map(|id| packages.get(id).map(|package| (*package).clone()))
            .collect(),
        programs,
    })
}

pub(super) fn npm_shipment(
    all: &Value,
    production: &Value,
    also: &BTreeSet<String>,
) -> (Value, Vec<String>) {
    let mut selected = Map::new();
    let mut missing = also.clone();
    for (listing, is_production) in [(production, true), (all, false)] {
        let Some(groups) = listing.as_object() else {
            continue;
        };
        for (license, entries) in groups {
            for entry in entries.as_array().into_iter().flatten() {
                let Some(name) = text(entry, "name") else {
                    continue;
                };
                let wanted = if is_production {
                    !name.starts_with(TYPE_ONLY_SCOPE)
                } else {
                    also.contains(name)
                };
                if !wanted {
                    continue;
                }
                missing.remove(name);
                if let Some(group) = selected
                    .entry(license.clone())
                    .or_insert_with(|| Value::Array(Vec::new()))
                    .as_array_mut()
                {
                    group.push(entry.clone());
                }
            }
        }
    }
    (Value::Object(selected), missing.into_iter().collect())
}

pub(super) fn npm_sources(selected: &Value) -> BTreeMap<(String, String), PathBuf> {
    let mut sources = BTreeMap::new();
    let groups = selected.as_object().into_iter().flatten();
    for entry in groups.flat_map(|(_, entries)| entries.as_array().into_iter().flatten()) {
        let Some(name) = text(entry, "name") else {
            continue;
        };
        for (version, path) in list(entry, "versions").iter().zip(list(entry, "paths")) {
            if let (Some(version), Some(path)) = (version.as_str(), path.as_str()) {
                sources.insert(
                    (name.to_string(), trim_js(version).to_string()),
                    PathBuf::from(path),
                );
            }
        }
    }
    sources
}
