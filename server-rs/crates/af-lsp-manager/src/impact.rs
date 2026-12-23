use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::jsonrpc::{NormalizedLocation, ReadQueryKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreEditImpactStatus {
    Complete,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactedFile {
    pub path: String,
    pub reference_count: usize,
    pub first_line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreEditImpact {
    pub status: PreEditImpactStatus,
    pub origin_path: String,
    pub definitions: Vec<NormalizedLocation>,
    pub type_definitions: Vec<NormalizedLocation>,
    pub reference_count: usize,
    pub affected_file_count: usize,
    pub affected_files: Vec<ImpactedFile>,
    pub cross_file: bool,
    pub missing_operations: Vec<ReadQueryKind>,
    pub truncated: bool,
}

pub struct PreEditImpactInput<'a> {
    pub origin_path: &'a str,
    pub definitions: &'a [NormalizedLocation],
    pub type_definitions: Option<&'a [NormalizedLocation]>,
    pub references: &'a [NormalizedLocation],
}

type LocationKey = (String, u32, u32, u32, u32);

fn location_key(loc: &NormalizedLocation) -> LocationKey {
    (
        loc.path.clone(),
        loc.range.start_line,
        loc.range.start_character,
        loc.range.end_line,
        loc.range.end_character,
    )
}

fn dedupe_locations(locations: &[NormalizedLocation]) -> Vec<NormalizedLocation> {
    let mut seen = BTreeSet::new();
    locations
        .iter()
        .filter(|loc| seen.insert(location_key(loc)))
        .cloned()
        .collect()
}

pub fn summarize_pre_edit_impact(input: PreEditImpactInput<'_>) -> PreEditImpact {
    let references = dedupe_locations(input.references);
    let mut per_file: BTreeMap<String, (usize, u32)> = BTreeMap::new();
    for loc in &references {
        let entry = per_file
            .entry(loc.path.clone())
            .or_insert((0, loc.range.start_line));
        entry.0 += 1;
        entry.1 = entry.1.min(loc.range.start_line);
    }
    let mut affected_files: Vec<ImpactedFile> = per_file
        .into_iter()
        .map(|(path, (reference_count, first_line))| ImpactedFile {
            path,
            reference_count,
            first_line,
        })
        .collect();
    affected_files.sort_by(|a, b| {
        b.reference_count
            .cmp(&a.reference_count)
            .then_with(|| a.path.cmp(&b.path))
    });
    let cross_file = affected_files.iter().any(|f| f.path != input.origin_path);
    let mut missing_operations = Vec::new();
    if input.type_definitions.is_none() {
        missing_operations.push(ReadQueryKind::TypeDefinition);
    }
    let status = if missing_operations.is_empty() {
        PreEditImpactStatus::Complete
    } else {
        PreEditImpactStatus::Partial
    };
    PreEditImpact {
        status,
        origin_path: input.origin_path.to_string(),
        definitions: dedupe_locations(input.definitions),
        type_definitions: input
            .type_definitions
            .map(dedupe_locations)
            .unwrap_or_default(),
        reference_count: references.len(),
        affected_file_count: affected_files.len(),
        affected_files,
        cross_file,
        missing_operations,
        truncated: false,
    }
}

pub fn bound_pre_edit_impact(mut impact: PreEditImpact, max_items: usize) -> PreEditImpact {
    let cap = max_items.max(1);
    let mut truncated = impact.truncated;
    if impact.definitions.len() > cap {
        impact.definitions.truncate(cap);
        truncated = true;
    }
    if impact.type_definitions.len() > cap {
        impact.type_definitions.truncate(cap);
        truncated = true;
    }
    if impact.affected_files.len() > cap {
        impact.affected_files.truncate(cap);
        truncated = true;
    }
    impact.truncated = truncated;
    impact
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::jsonrpc::NormalizedRange;
    use super::*;

    fn loc(path: &str, line: u32, ch: u32) -> NormalizedLocation {
        NormalizedLocation {
            path: path.to_string(),
            range: NormalizedRange {
                start_line: line,
                start_character: ch,
                end_line: line,
                end_character: ch + 3,
                encoding: "utf-8".to_string(),
            },
        }
    }

    #[test]
    fn groups_dedupes_and_orders_references_by_file() {
        let defs = vec![loc("src/lib.rs", 0, 7), loc("src/lib.rs", 0, 7)];
        let types = vec![loc("src/types.rs", 2, 11)];
        let refs = vec![
            loc("src/lib.rs", 4, 1),
            loc("src/a.rs", 9, 2),
            loc("src/a.rs", 3, 2),
            loc("src/a.rs", 3, 2),
            loc("src/b.rs", 1, 0),
        ];
        let impact = summarize_pre_edit_impact(PreEditImpactInput {
            origin_path: "src/lib.rs",
            definitions: &defs,
            type_definitions: Some(&types),
            references: &refs,
        });
        assert_eq!(impact.status, PreEditImpactStatus::Complete);
        assert_eq!(impact.definitions.len(), 1);
        assert_eq!(impact.type_definitions, types);
        assert_eq!(impact.reference_count, 4);
        assert_eq!(impact.affected_file_count, 3);
        assert_eq!(
            impact
                .affected_files
                .iter()
                .map(|f| (f.path.as_str(), f.reference_count, f.first_line))
                .collect::<Vec<_>>(),
            vec![("src/a.rs", 2, 3), ("src/b.rs", 1, 1), ("src/lib.rs", 1, 4)]
        );
        assert!(impact.cross_file);
        assert!(impact.missing_operations.is_empty());
        assert!(!impact.truncated);
    }

    #[test]
    fn missing_type_definition_is_partial_and_same_file_is_not_cross_file() {
        let defs = vec![loc("src/lib.rs", 0, 0)];
        let refs = vec![loc("src/lib.rs", 2, 0), loc("src/lib.rs", 5, 0)];
        let impact = summarize_pre_edit_impact(PreEditImpactInput {
            origin_path: "src/lib.rs",
            definitions: &defs,
            type_definitions: None,
            references: &refs,
        });
        assert_eq!(impact.status, PreEditImpactStatus::Partial);
        assert_eq!(
            impact.missing_operations,
            vec![ReadQueryKind::TypeDefinition]
        );
        assert!(impact.type_definitions.is_empty());
        assert!(!impact.cross_file);
        assert_eq!(impact.affected_file_count, 1);
        assert_eq!(impact.affected_files[0].first_line, 2);
    }

    #[test]
    fn zero_references_is_complete_with_empty_impact() {
        let impact = summarize_pre_edit_impact(PreEditImpactInput {
            origin_path: "src/lib.rs",
            definitions: &[],
            type_definitions: Some(&[]),
            references: &[],
        });
        assert_eq!(impact.status, PreEditImpactStatus::Complete);
        assert_eq!(impact.reference_count, 0);
        assert_eq!(impact.affected_file_count, 0);
        assert!(impact.affected_files.is_empty());
        assert!(!impact.cross_file);
    }

    #[test]
    fn bound_truncates_lists_but_keeps_true_totals() {
        let defs: Vec<_> = (0..5).map(|i| loc("src/lib.rs", i, 0)).collect();
        let refs: Vec<_> = (0..6).map(|i| loc(&format!("src/f{i}.rs"), 0, 0)).collect();
        let impact = summarize_pre_edit_impact(PreEditImpactInput {
            origin_path: "src/lib.rs",
            definitions: &defs,
            type_definitions: Some(&defs),
            references: &refs,
        });
        let bounded = bound_pre_edit_impact(impact, 2);
        assert_eq!(bounded.definitions.len(), 2);
        assert_eq!(bounded.type_definitions.len(), 2);
        assert_eq!(bounded.affected_files.len(), 2);
        assert_eq!(bounded.affected_file_count, 6);
        assert_eq!(bounded.reference_count, 6);
        assert!(bounded.truncated);

        let untouched = bound_pre_edit_impact(
            summarize_pre_edit_impact(PreEditImpactInput {
                origin_path: "src/lib.rs",
                definitions: &defs[..1],
                type_definitions: None,
                references: &refs[..1],
            }),
            0,
        );
        assert_eq!(untouched.definitions.len(), 1);
        assert!(!untouched.truncated);
    }

    #[test]
    fn wire_shape_is_camel_case_with_snake_case_enums() {
        let impact = summarize_pre_edit_impact(PreEditImpactInput {
            origin_path: "src/lib.rs",
            definitions: &[],
            type_definitions: None,
            references: &[loc("src/a.rs", 1, 0)],
        });
        let wire = serde_json::to_value(&impact).expect("serialize impact");
        assert_eq!(wire["status"], json!("partial"));
        assert_eq!(wire["originPath"], json!("src/lib.rs"));
        assert_eq!(wire["missingOperations"], json!(["type_definition"]));
        assert_eq!(wire["affectedFileCount"], json!(1));
        assert_eq!(wire["affectedFiles"][0]["referenceCount"], json!(1));
        assert_eq!(wire["crossFile"], json!(true));
        let back: PreEditImpact = serde_json::from_value(wire).expect("round trip");
        assert_eq!(back, impact);
    }
}
