use std::collections::BTreeSet;
use std::path::Path;

use af_core::ledger::Record;
use af_core::record::{Payload, StackPin};
use af_evidence::glob;
use af_evidence::judge::{
    self, GrammarCtx, JudgeRules, StackRules, casefold, grammar, in_link_scope, is_link,
    normalize_repo_rel, pub_lock_closed, uv_lock_closed,
};
use serde_json::Value;

use crate::gitctl::Ctl;
use crate::start::Pinned;
use crate::store::RunDir;
use crate::verify::{DEFAULT_TEST_PATHS, stack_profile};

pub const RESERVED_KEY: &str = af_core::graph::RESERVED_PROMPT_REF;
pub const MODE_TREE: u32 = 0o040_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub mode: u32,
    pub oid: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateInput {
    pub id: String,
    pub argv: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackRulesInput {
    pub id: String,
    pub profile: String,
    pub root: String,
    pub provision_root: String,
    pub test_paths: Vec<String>,
    pub test_config_paths: Vec<String>,
    pub judge_inputs: Vec<String>,
    pub packages: Vec<String>,
    pub gates: Vec<GateInput>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclFinding {
    pub code: &'static str,
    pub message: String,
}

pub fn json_strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_ls_tree_z(raw: &[u8]) -> Result<Vec<TreeEntry>, String> {
    let mut out = Vec::new();
    for entry in raw.split(|b| *b == 0) {
        if entry.is_empty() {
            continue;
        }
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            return Err("malformed ls-tree record: missing tab separator".into());
        };
        let hdr = std::str::from_utf8(&entry[..tab])
            .map_err(|_| "malformed ls-tree header: non-UTF8".to_owned())?;
        let mut cols = hdr.split_ascii_whitespace();
        let Some(mode_str) = cols.next() else {
            return Err("malformed ls-tree header: missing mode".into());
        };
        let Some(_kind) = cols.next() else {
            return Err("malformed ls-tree header: missing object type".into());
        };
        let Some(oid_str) = cols.next() else {
            return Err("malformed ls-tree header: missing oid".into());
        };
        if cols.next().is_some() {
            return Err("malformed ls-tree header: extra fields".into());
        }
        let Some(mode) = judge::parse_git_mode(mode_str) else {
            return Err(format!("malformed ls-tree mode '{mode_str}'"));
        };
        out.push(TreeEntry {
            mode,
            oid: oid_str.to_owned(),
            path: af_core::paths::encode(&entry[tab + 1..]),
        });
    }
    Ok(out)
}

pub fn read_tree(ctl: &Ctl, repo: &Path, tree_ref: &str) -> Result<Vec<TreeEntry>, String> {
    let raw = ctl
        .observe(repo, &["ls-tree", "-r", "-t", "-z", tree_ref])
        .map_err(|e| e.to_string())?;
    parse_ls_tree_z(&raw)
}

pub fn head_links(entries: &[TreeEntry]) -> Vec<&str> {
    entries
        .iter()
        .filter(|e| is_link(e.mode))
        .map(|e| e.path.as_str())
        .collect()
}

fn effective_test_paths(v: &Value) -> Vec<String> {
    if v.is_null() {
        DEFAULT_TEST_PATHS.iter().map(|s| (*s).to_owned()).collect()
    } else {
        json_strings(v)
    }
}

pub(crate) fn from_pinned(pinned: &[Pinned]) -> Vec<StackRulesInput> {
    pinned
        .iter()
        .map(|p| {
            let prof = p.profile();
            let gates = prof["gates"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|g| GateInput {
                            id: g["id"].as_str().unwrap_or("").to_owned(),
                            argv: json_strings(&g["command"]),
                        })
                        .collect()
                })
                .unwrap_or_default();
            StackRulesInput {
                id: p.id().to_owned(),
                profile: p.profile_name().to_owned(),
                root: p.root().to_owned(),
                provision_root: p.provision_root().to_owned(),
                test_paths: effective_test_paths(&prof["test_paths"]),
                test_config_paths: json_strings(&prof["test_config_paths"]),
                judge_inputs: json_strings(&prof["judge_inputs"]),
                packages: json_strings(&prof["provision"]["packages"]),
                gates,
            }
        })
        .collect()
}

pub(crate) fn from_run_bundle(dir: &RunDir, pins: &[StackPin]) -> Option<Vec<StackRulesInput>> {
    pins.iter()
        .map(|pin| {
            let sp = stack_profile(dir, pin)?;
            Some(StackRulesInput {
                id: sp.pin.id,
                profile: sp.pin.profile,
                root: sp.pin.root,
                provision_root: sp.pin.provision_root,
                test_paths: if sp.test_paths_null {
                    DEFAULT_TEST_PATHS.iter().map(|s| (*s).to_owned()).collect()
                } else {
                    sp.test_paths
                },
                test_config_paths: sp.test_config_paths,
                judge_inputs: sp.judge_inputs,
                packages: sp.packages,
                gates: sp
                    .gates
                    .into_iter()
                    .map(|g| GateInput {
                        id: g.id,
                        argv: g.argv,
                    })
                    .collect(),
            })
        })
        .collect()
}

pub fn compose(inputs: &[StackRulesInput]) -> Vec<(String, JudgeRules)> {
    inputs
        .iter()
        .map(|s| {
            let sr = StackRules {
                root: s.root.clone(),
                provision_root: s.provision_root.clone(),
                test_config_paths: s.test_config_paths.clone(),
                judge_inputs: s.judge_inputs.clone(),
                packages: s.packages.clone(),
                gates: s.gates.iter().map(|g| g.argv.clone()).collect(),
            };
            (s.id.clone(), judge::rules(&sr))
        })
        .collect()
}

pub fn judge_rules_compat(records: &[Record]) -> Result<(), String> {
    let Some(bundle) = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b),
        _ => None,
    }) else {
        return Ok(());
    };
    let want = judge::judge_rules_ledger_digest();
    match bundle.graph.prompts.get(RESERVED_KEY) {
        Some(got) if got == &want => Ok(()),
        Some(got) => Err(format!(
            "judge_rules pin mismatch ({RESERVED_KEY} = {got}, expected {want})"
        )),
        None => Err(format!(
            "judge_rules pin missing ({RESERVED_KEY}, expected {want})"
        )),
    }
}

fn normalize_dir(dir: &str) -> String {
    let trimmed = dir.trim_end_matches('/');
    if trimmed.is_empty() {
        ".".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn under_dir(path: &str, dir: &str) -> bool {
    let norm = normalize_dir(dir);
    if norm == "." {
        return true;
    }
    let cf_path = casefold(path);
    let cf_dir = casefold(&norm);
    cf_path == cf_dir || cf_path.starts_with(&format!("{cf_dir}/"))
}

fn rel_join(dir: &str, file: &str) -> String {
    let norm = normalize_dir(dir);
    if norm == "." {
        file.to_owned()
    } else {
        format!("{norm}/{file}")
    }
}

fn link_label(mode: u32) -> &'static str {
    if mode == judge::MODE_GITLINK {
        "gitlink"
    } else {
        "symlink"
    }
}

fn check_real_dirs(inputs: &[StackRulesInput], tree: &[TreeEntry]) -> Vec<DeclFinding> {
    let mut findings = Vec::new();
    for s in inputs {
        for (field, raw_dir) in [("root", &s.root), ("provision_root", &s.provision_root)] {
            let dir = normalize_dir(raw_dir);
            if dir == "." {
                continue;
            }
            for prefix in af_decl::stacks::prefixes(&dir) {
                match tree.iter().find(|e| e.path == prefix) {
                    None => {
                        findings.push(DeclFinding {
                            code: "unsafe_path",
                            message: format!(
                                "stack {}: {} '{}' component '{}' is missing from the base commit — commit a real directory and try again",
                                s.id, field, raw_dir, prefix
                            ),
                        });
                        break;
                    }
                    Some(entry) if entry.mode != MODE_TREE => {
                        findings.push(DeclFinding {
                            code: "unsafe_path",
                            message: format!(
                                "stack {}: {} '{}' has non-directory component '{}' (mode {:06o}) in the base commit — real directories only",
                                s.id, field, raw_dir, prefix, entry.mode
                            ),
                        });
                        break;
                    }
                    Some(_) => {}
                }
            }
        }
    }
    findings
}

fn stack_roots(inputs: &[StackRulesInput]) -> Vec<&str> {
    let mut roots = Vec::with_capacity(inputs.len() * 2);
    for s in inputs {
        roots.push(s.root.as_str());
        roots.push(s.provision_root.as_str());
    }
    roots
}

fn check_base_links(inputs: &[StackRulesInput], tree: &[TreeEntry]) -> Vec<DeclFinding> {
    let roots = stack_roots(inputs);
    let mut findings = Vec::new();
    for entry in tree {
        if is_link(entry.mode) && in_link_scope(&entry.path, &roots) {
            findings.push(DeclFinding {
                code: "unsafe_path",
                message: format!(
                    "base commit contains {} '{}' inside link scope — replace links in stack directories and .agent-flow/ before starting",
                    link_label(entry.mode),
                    entry.path
                ),
            });
        }
    }
    findings
}

/// Count symlink/gitlink entries in `tree` that fall outside `LinkScope`.
pub fn out_of_root_link_count(inputs: &[StackRulesInput], tree: &[TreeEntry]) -> usize {
    let roots = stack_roots(inputs);
    tree.iter()
        .filter(|entry| is_link(entry.mode) && !in_link_scope(&entry.path, &roots))
        .count()
}

/// Format the informational banner warning about out-of-root links materialized as regular files during verify.
pub fn link_banner_text(count: usize) -> String {
    format!(
        "{count} out-of-root link(s) outside link scope — clean verify checkouts set core.symlinks=false and materialize out-of-root links as regular files"
    )
}

/// Parse NUL-delimited `git status --porcelain=v1 -z` entries into percent-encoded relative paths.
pub fn parse_status_z(raw: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for rec in raw.split(|b| *b == 0) {
        if rec.is_empty() {
            continue;
        }
        if skip_next {
            skip_next = false;
            continue;
        }
        if rec.len() < 4 || rec[2] != b' ' {
            continue;
        }
        if rec[0] == b'R' || rec[0] == b'C' {
            skip_next = true;
        }
        out.push(af_core::paths::encode(&rec[3..]));
    }
    out
}

/// List declaration paths under `.agent-flow/` that are dirty or untracked in the leader working tree.
pub fn dirty_declaration_paths(ctl: &Ctl, leader: &Path) -> Result<Vec<String>, String> {
    let tracked = ctl
        .observe(
            leader,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--",
                ".agent-flow/team.yaml",
                ".agent-flow/profiles",
            ],
        )
        .map_err(|e| e.to_string())?;
    let local_overrides = ctl
        .observe(
            leader,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignored=matching",
                "--",
                ".agent-flow/stacks.local.yaml",
                ".agent-flow/profiles/*.local.yaml",
            ],
        )
        .map_err(|e| e.to_string())?;
    let mut paths: BTreeSet<String> = af_core::sort::btree_set(parse_status_z(&tracked));
    paths.extend(parse_status_z(&local_overrides));
    Ok(paths.into_iter().collect())
}

/// Format the warning banner noting uncommitted declaration files read from the leader working tree.
pub fn decl_dirty_banner_text(paths: &[String]) -> String {
    format!(
        "uncommitted declaration file(s) in the working tree ({}) take effect while base commit / verify checkout stays at HEAD — commit them or expect working-tree declarations against committed code",
        paths.join(", ")
    )
}

fn stack_lock_candidates(s: &StackRulesInput, tree: &[TreeEntry]) -> Vec<TreeEntry> {
    let mut out = Vec::new();
    for entry in tree {
        if entry.mode == MODE_TREE || is_link(entry.mode) {
            continue;
        }
        if under_dir(&entry.path, &s.root) || under_dir(&entry.path, &s.provision_root) {
            out.push(entry.clone());
        }
    }
    out
}

fn base_name_cf(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    casefold(name)
}

fn check_stack_grammar(
    s: &StackRulesInput,
    tree: &[TreeEntry],
    read_blob: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<String>, String> {
    let mut reasons = Vec::new();
    let npm_lock_a = casefold(&rel_join(&s.provision_root, "package-lock.json"));
    let npm_lock_b = casefold(&rel_join(&s.provision_root, "npm-shrinkwrap.json"));
    if let Some(found) = tree.iter().find(|e| {
        let cf = casefold(&e.path);
        cf == npm_lock_a || cf == npm_lock_b
    }) {
        reasons.push(format!(
            "npm provisioning lock '{}' places stack gates out of grammar",
            found.path
        ));
    }
    for entry in stack_lock_candidates(s, tree) {
        let name = base_name_cf(&entry.path);
        if name == "uv.lock" {
            let bytes = read_blob(&entry.oid)?;
            if let Err(why) = uv_lock_closed(&bytes) {
                reasons.push(format!(
                    "'{}' fails closed uv.lock schema: {why}",
                    entry.path
                ));
            }
        } else if name == "pubspec.lock" {
            let bytes = read_blob(&entry.oid)?;
            if let Err(why) = pub_lock_closed(&bytes) {
                reasons.push(format!(
                    "'{}' fails closed pubspec.lock schema: {why}",
                    entry.path
                ));
            }
        } else if name == "pubspec_overrides.yaml" {
            reasons.push(format!(
                "'{}' puts dart dependency closure out of grammar",
                entry.path
            ));
        } else if name == "pubspec.yaml" {
            let bytes = read_blob(&entry.oid)?;
            match judge::locks::parse_strict_yaml(&bytes) {
                Err(why) => reasons.push(format!("'{}' YAML parse error: {why}", entry.path)),
                Ok(val) if val.get("dependency_overrides").is_some() => {
                    reasons.push(format!(
                        "'{}' declares dependency_overrides (out of grammar)",
                        entry.path
                    ));
                }
                Ok(_) => {}
            }
        }
    }
    let ctx = GrammarCtx {
        test_paths: s.test_paths.clone(),
    };
    for gate in &s.gates {
        if let Err(why) = grammar(&gate.argv, &ctx) {
            reasons.push(format!(
                "gate '{}' [{}] is out of grammar: {why}",
                gate.id,
                gate.argv.join(" ")
            ));
        }
    }
    Ok(reasons)
}

fn collect_candidates(
    s: &StackRulesInput,
    tree: &[TreeEntry],
    read_blob: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Vec<String> {
    let mut found = BTreeSet::new();
    let candidate_globs = [
        "package.json",
        ".npmrc",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "uv.lock",
        "pubspec.lock",
        "*.config.*",
        ".*rc*",
    ];
    for entry in tree {
        if entry.mode == MODE_TREE || is_link(entry.mode) {
            continue;
        }
        if !under_dir(&entry.path, &s.root) && !under_dir(&entry.path, &s.provision_root) {
            continue;
        }
        let name = base_name_cf(&entry.path);
        if candidate_globs.iter().any(|g| glob::matches(g, &name)) {
            found.insert(entry.path.clone());
        }
        if name == "package.json"
            && let Ok(bytes) = read_blob(&entry.oid)
            && let Ok(val) = serde_json::from_slice::<Value>(&bytes)
            && let Some(scripts) = val.get("scripts").and_then(Value::as_object)
        {
            for cmd in scripts.values().filter_map(Value::as_str) {
                for tok in cmd.split_whitespace() {
                    if !tok.starts_with('-')
                        && (tok.contains('/') || tok.contains('.'))
                        && let Some(norm) = normalize_repo_rel(&s.root, tok)
                    {
                        found.insert(norm);
                    }
                }
            }
        }
    }
    for gate in &s.gates {
        for tok in gate.argv.iter().skip(1) {
            if !tok.starts_with('-')
                && (tok.contains('/') || tok.contains('.'))
                && let Some(norm) = normalize_repo_rel(&s.root, tok)
            {
                found.insert(norm);
            }
        }
    }
    found.into_iter().take(12).collect()
}

fn matches_any_file(patterns: &[String], tree: &[TreeEntry]) -> bool {
    let folded: Vec<String> = patterns.iter().map(|p| casefold(p)).collect();
    tree.iter()
        .filter(|e| e.mode != MODE_TREE && !is_link(e.mode))
        .any(|e| glob::any(&folded, &casefold(&e.path)))
}

pub fn check_declared(
    inputs: &[StackRulesInput],
    tree: &[TreeEntry],
    read_blob: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<DeclFinding>, String> {
    let mut findings = check_real_dirs(inputs, tree);
    findings.extend(check_base_links(inputs, tree));
    for s in inputs {
        let reasons = check_stack_grammar(s, tree, read_blob)?;
        if reasons.is_empty() {
            continue;
        }
        let declared_ok = !s.judge_inputs.is_empty() && matches_any_file(&s.judge_inputs, tree);
        if declared_ok {
            continue;
        }
        let candidates = collect_candidates(s, tree, read_blob);
        let hint = if s.judge_inputs.is_empty() {
            "declare non-empty `judge_inputs`"
        } else {
            "`judge_inputs` matched 0 files in the base commit; declare patterns matching at least one base file"
        };
        let cand_text = if candidates.is_empty() {
            "(none found)".to_owned()
        } else {
            candidates.join(", ")
        };
        findings.push(DeclFinding {
            code: "judge_inputs_undeclared",
            message: format!(
                "stack {}: {} ({}) — {} in .agent-flow/profiles/{}@{}.local.yaml (or .agent-flow/profiles/{}.local.yaml); heuristic candidates (untrusted): {}",
                s.id,
                hint,
                reasons.join("; "),
                hint,
                s.profile,
                s.id,
                s.profile,
                cand_text
            ),
        });
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::record::StackSelectedBy;
    use serde_json::{Map, json};

    fn sample_pin(id: &str, root: &str, prov: &str) -> StackPin {
        StackPin {
            id: id.into(),
            profile: "python".into(),
            digest: "d".into(),
            root: root.into(),
            provision_root: prov.into(),
            depends_on: Vec::new(),
            gates_always: false,
            selected_by: StackSelectedBy::Team,
            overrides_team: false,
            ignored_overrides: Vec::new(),
            signals: Vec::new(),
            disagreement: None,
            local_override_digest: None,
            gradle_init: Vec::new(),
        }
    }

    #[test]
    fn from_run_bundle_returns_none_if_any_pin_fails_to_resolve() {
        let base = std::env::temp_dir().join(format!("af-judge-rules-f5-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("agent-flow")).unwrap();
        let dir = RunDir::create(&base, "01900000-0000-7000-8000-000000000001").unwrap();
        let lock = dir.lock().unwrap();
        dir.ensure_dir(&lock, "bundle").unwrap();
        let yaml = "id: python\nbranching: {base: main, integration: main}\ngates: [{id: test, command: [pytest, -q]}]\njudge_inputs: [scripts/**]\n";
        let good_copy = json!({
            "base": {"label": "p.yaml", "text": yaml},
            "local": null,
            "stack_local": null,
        });
        let good_resolved = af_decl::profile::resolve(
            "python",
            None,
            Some(af_decl::profile::Source {
                label: "p.yaml".into(),
                bytes: yaml.as_bytes().to_vec(),
            }),
            None,
            None,
        )
        .unwrap();
        dir.write_in(
            &lock,
            "bundle",
            "profile.good.json",
            &serde_json::to_vec(&good_copy).unwrap(),
        )
        .unwrap();
        let mut p1 = sample_pin("good", "svc", "svc");
        p1.digest = good_resolved.digest.clone();
        let p2 = sample_pin("bad", "app", "app");
        let got = from_run_bundle(&dir, &[p1.clone()]).expect("single valid pin resolves");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].judge_inputs, vec!["scripts/**"]);
        let expected_rules = compose(&[StackRulesInput {
            id: "good".into(),
            profile: "python".into(),
            root: "svc".into(),
            provision_root: "svc".into(),
            test_paths: DEFAULT_TEST_PATHS.iter().map(|s| (*s).to_owned()).collect(),
            test_config_paths: Vec::new(),
            judge_inputs: vec!["scripts/**".into()],
            packages: Vec::new(),
            gates: vec![GateInput {
                id: "test".into(),
                argv: vec!["pytest".into(), "-q".into()],
            }],
        }]);
        assert_eq!(compose(&got), expected_rules);
        assert!(from_run_bundle(&dir, &[p1, p2]).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn judge_rules_compat_rejects_missing_and_mismatched_pins() {
        let make_records = |prompts: Map<String, Value>| -> Vec<Record> {
            let bp: af_core::record::BundlePinned = serde_json::from_value(json!({
                "graph": {
                    "id": "bugfix",
                    "version": 1,
                    "digest_source": "ds",
                    "digest_expanded": "de",
                    "treatment_digest": "td",
                    "subgraphs": {},
                    "node_types": {},
                    "prompts": prompts,
                    "loader_format": "yaml",
                    "source": null,
                    "eval_status": "experimental",
                    "selected_by": "explicit"
                },
                "team": null,
                "skills": {},
                "skills_placements": {},
                "profile": {
                    "stacks": [],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d",
                    "stacks_declaration_digest": "sd",
                    "effective_digest": "e"
                }
            }))
            .unwrap();
            let actor: af_core::record::Actor =
                serde_json::from_value(json!({"kind": "controller"})).unwrap();
            vec![Record {
                seq: 1,
                ts: "2026-01-01T00:00:00Z".into(),
                kind: "bundle.pinned".into(),
                task: None,
                attempt: None,
                actor,
                payload: Payload::BundlePinned(bp),
                hash: "1".into(),
            }]
        };
        assert!(judge_rules_compat(&make_records(Map::new())).is_err());
        let mut wrong = Map::new();
        wrong.insert(RESERVED_KEY.into(), json!("0000"));
        assert!(judge_rules_compat(&make_records(wrong)).is_err());
        let mut right = Map::new();
        right.insert(
            RESERVED_KEY.into(),
            json!(judge::judge_rules_ledger_digest()),
        );
        assert!(judge_rules_compat(&make_records(right)).is_ok());
    }

    #[test]
    fn check_declared_enforces_real_dirs_links_and_out_of_grammar_declaration() {
        let stack = StackRulesInput {
            id: "api".into(),
            profile: "node".into(),
            root: "svc".into(),
            provision_root: "svc".into(),
            test_paths: DEFAULT_TEST_PATHS.iter().map(|s| (*s).to_owned()).collect(),
            test_config_paths: Vec::new(),
            judge_inputs: Vec::new(),
            packages: Vec::new(),
            gates: vec![GateInput {
                id: "lint".into(),
                argv: vec!["sh".into(), "scripts/gate.sh".into()],
            }],
        };
        let tree_ok = vec![
            TreeEntry {
                mode: MODE_TREE,
                oid: "t1".into(),
                path: "svc".into(),
            },
            TreeEntry {
                mode: 0o100_644,
                oid: "b1".into(),
                path: "svc/scripts/gate.sh".into(),
            },
        ];
        let mut no_blobs = |_oid: &str| -> Result<Vec<u8>, String> { Ok(Vec::new()) };
        let f_missing_decl =
            check_declared(std::slice::from_ref(&stack), &tree_ok, &mut no_blobs).unwrap();
        assert_eq!(f_missing_decl.len(), 1);
        assert_eq!(f_missing_decl[0].code, "judge_inputs_undeclared");

        let mut declared = stack.clone();
        declared.judge_inputs = vec!["svc/scripts/gate.sh".into()];
        assert!(
            check_declared(std::slice::from_ref(&declared), &tree_ok, &mut no_blobs)
                .unwrap()
                .is_empty()
        );

        let mut tree_with_af_link = tree_ok.clone();
        tree_with_af_link.push(TreeEntry {
            mode: judge::MODE_SYMLINK,
            oid: "l1".into(),
            path: ".agent-flow/notes/x".into(),
        });
        let f_link = check_declared(&[declared], &tree_with_af_link, &mut no_blobs).unwrap();
        assert!(
            f_link
                .iter()
                .any(|f| f.code == "unsafe_path" && f.message.contains(".agent-flow/notes/x"))
        );

        let mut tree_bad_dir = tree_ok;
        tree_bad_dir[0].mode = judge::MODE_SYMLINK;
        let f_dir = check_declared(&[stack], &tree_bad_dir, &mut no_blobs).unwrap();
        assert!(f_dir.iter().any(|f| f.code == "unsafe_path"));
    }

    #[test]
    fn parse_ls_tree_z_preserves_modes_and_non_utf8_paths() {
        let mut raw = b"040000 tree abcdef\tsvc\x00120000 blob 123456\tsvc/".to_vec();
        raw.extend_from_slice(&[0xff, b'\0']);
        let parsed = parse_ls_tree_z(&raw).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].mode, MODE_TREE);
        assert_eq!(parsed[0].path, "svc");
        assert_eq!(parsed[1].mode, judge::MODE_SYMLINK);
        assert_eq!(parsed[1].path, "svc/%FF");
    }

    #[test]
    fn out_of_root_link_count_and_parse_status_z_behave_as_specified() {
        let s = StackRulesInput {
            id: "web".into(),
            profile: "node".into(),
            root: "web".into(),
            provision_root: "web".into(),
            test_paths: vec![],
            test_config_paths: vec![],
            judge_inputs: vec![],
            packages: vec![],
            gates: vec![],
        };
        let tree = vec![
            TreeEntry {
                mode: judge::MODE_SYMLINK,
                oid: "a".into(),
                path: "docs/ext-link".into(),
            },
            TreeEntry {
                mode: judge::MODE_GITLINK,
                oid: "b".into(),
                path: "vendor/sub".into(),
            },
            TreeEntry {
                mode: judge::MODE_SYMLINK,
                oid: "c".into(),
                path: "web/in-scope".into(),
            },
            TreeEntry {
                mode: judge::MODE_SYMLINK,
                oid: "d".into(),
                path: ".agent-flow/notes/link".into(),
            },
        ];
        assert_eq!(out_of_root_link_count(&[s], &tree), 2);

        let raw = b" M .agent-flow/team.yaml\x00?? .agent-flow/profiles/node.local.yaml\x00R  .agent-flow/profiles/a.yaml\x00.agent-flow/profiles/old.yaml\x00";
        assert_eq!(
            parse_status_z(raw),
            vec![
                ".agent-flow/team.yaml",
                ".agent-flow/profiles/node.local.yaml",
                ".agent-flow/profiles/a.yaml",
            ]
        );
    }
}
