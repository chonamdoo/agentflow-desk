use serde_json::Value as J;

use crate::error::DeclError;
use crate::schema::{Cx, R, boolean, index, obj, rel_glob, seq, text};
use crate::yaml::{self, Node};

pub const REPO_RULES_REL: &str = ".agent-flow/review-rules.yaml";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleEntry {
    pub path: String,
    pub rule: String,
    pub merge_system_rule: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoReviewRules {
    pub rules: Vec<RuleEntry>,
    pub exclude: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinRule {
    pub id: &'static str,
    pub patterns: &'static [&'static str],
    pub asset_path: &'static str,
}

pub const BUILTIN_RULES: &[BuiltinRule] = &[
    BuiltinRule {
        id: "rust",
        patterns: &["**/*.rs"],
        asset_path: "templates/_shared/review/rules/rust.md",
    },
    BuiltinRule {
        id: "typescript",
        patterns: &["**/*.{ts,tsx,js,jsx,mjs,cjs,mts,cts}"],
        asset_path: "templates/_shared/review/rules/typescript.md",
    },
    BuiltinRule {
        id: "python",
        patterns: &["**/*.{py,pyi}"],
        asset_path: "templates/_shared/review/rules/python.md",
    },
    BuiltinRule {
        id: "kotlin",
        patterns: &["**/*.{kt,kts}"],
        asset_path: "templates/_shared/review/rules/kotlin.md",
    },
    BuiltinRule {
        id: "java",
        patterns: &["**/*.java"],
        asset_path: "templates/_shared/review/rules/java.md",
    },
    BuiltinRule {
        id: "gradle",
        patterns: &[
            "**/build.gradle",
            "**/build.gradle.kts",
            "**/settings.gradle",
            "**/settings.gradle.kts",
            "**/*.gradle",
        ],
        asset_path: "templates/_shared/review/rules/gradle.md",
    },
    BuiltinRule {
        id: "yaml_ci",
        patterns: &[".github/workflows/**/*.{yaml,yml}", "**/*.{yaml,yml}"],
        asset_path: "templates/_shared/review/rules/yaml_ci.md",
    },
    BuiltinRule {
        id: "sql",
        patterns: &["**/*.sql"],
        asset_path: "templates/_shared/review/rules/sql.md",
    },
    BuiltinRule {
        id: "shell",
        patterns: &["**/*.{sh,bash,zsh}"],
        asset_path: "templates/_shared/review/rules/shell.md",
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleGroup {
    pub rule_id: String,
    pub source: String,
    pub pattern: String,
    pub body: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedRuleSet {
    pub groups: Vec<RuleGroup>,
    pub rule_config_sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileReviewConfig {
    pub require_full_coverage: bool,
    pub exclude: Vec<String>,
    pub rules: Vec<RuleEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileReviewAngle {
    pub id: String,
    pub prompt: String,
    pub requires: Option<String>,
    pub task_terms: Vec<String>,
    pub path_globs: Vec<String>,
}

pub fn profile_review_angles(profile: &J) -> Vec<ProfileReviewAngle> {
    let Some(arr) = profile.get("review_angles").and_then(J::as_array) else {
        return Vec::new();
    };
    let str_list = |map: &serde_json::Map<String, J>, key: &str| -> Vec<String> {
        map.get(key)
            .and_then(J::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(J::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    arr.iter()
        .filter_map(|item| {
            let map = item.as_object()?;
            let id = map.get("id")?.as_str()?.to_owned();
            let prompt = map.get("prompt")?.as_str()?.to_owned();
            let requires = map.get("requires").and_then(J::as_str).map(str::to_owned);
            Some(ProfileReviewAngle {
                id,
                prompt,
                requires,
                task_terms: str_list(map, "task_terms"),
                path_globs: str_list(map, "path_globs"),
            })
        })
        .collect()
}

pub fn select_review_angles(
    angles: &[ProfileReviewAngle],
    changed_paths: &[String],
    spec_terms: &str,
) -> Vec<ProfileReviewAngle> {
    let spec_lower = spec_terms.to_ascii_lowercase();
    let mut selected = Vec::new();
    for angle in angles {
        if angle.id == "correctness" {
            continue;
        }
        let unconditional = angle.path_globs.is_empty() && angle.task_terms.is_empty();
        let path_hit = !angle.path_globs.is_empty()
            && changed_paths
                .iter()
                .any(|p| angle.path_globs.iter().any(|g| glob_match(g, p)));
        let term_hit = !angle.task_terms.is_empty()
            && angle
                .task_terms
                .iter()
                .any(|t| !t.is_empty() && spec_lower.contains(&t.to_ascii_lowercase()));
        if unconditional || path_hit || term_hit {
            selected.push(angle.clone());
        }
    }
    selected
}

pub fn profile_review_config(profile: &J) -> ProfileReviewConfig {
    let Some(rev) = profile.get("review").and_then(J::as_object) else {
        return ProfileReviewConfig::default();
    };
    let require_full_coverage = rev
        .get("require_full_coverage")
        .and_then(J::as_bool)
        .unwrap_or(false);
    let exclude = rev
        .get("exclude")
        .and_then(J::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(J::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let rules = rev
        .get("rules")
        .and_then(J::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let map = item.as_object()?;
                    let path = map.get("path")?.as_str()?.to_owned();
                    let rule = map.get("rule")?.as_str()?.to_owned();
                    let merge_system_rule = map
                        .get("merge_system_rule")
                        .and_then(J::as_bool)
                        .unwrap_or(false);
                    Some(RuleEntry {
                        path,
                        rule,
                        merge_system_rule,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    ProfileReviewConfig {
        require_full_coverage,
        exclude,
        rules,
    }
}

pub(crate) fn validate_rule_entries(cx: &Cx, node: &Node, path: &str) -> R<()> {
    for (i, item) in seq(cx, node, path)?.iter().enumerate() {
        let p = index(path, i);
        let entry = obj(cx, item, &p, &["path", "rule", "merge_system_rule"])?;
        rel_glob(cx, entry.req(cx, "path")?, &entry.at("path"))?;
        text(cx, entry.req(cx, "rule")?, &entry.at("rule"))?;
        if let Some(m) = entry.get("merge_system_rule") {
            boolean(cx, m, &entry.at("merge_system_rule"))?;
        }
    }
    Ok(())
}

pub fn parse_repo_rules(file: &str, bytes: &[u8]) -> Result<RepoReviewRules, DeclError> {
    let mut cx = Cx::new();
    let src = cx.add(file);
    let root = yaml::load(bytes, file, src)?;
    let top = obj(&cx, &root, "", &["rules", "exclude"])?;
    let mut out = RepoReviewRules::default();
    if let Some(rules_node) = top.get("rules") {
        validate_rule_entries(&cx, rules_node, "rules")?;
        for item in seq(&cx, rules_node, "rules")? {
            let entry = obj(&cx, item, "rules[]", &["path", "rule", "merge_system_rule"])?;
            let path = entry
                .req(&cx, "path")?
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let rule = entry
                .req(&cx, "rule")?
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let merge_system_rule = entry
                .get("merge_system_rule")
                .is_some_and(|n| matches!(n.value, yaml::Value::Bool(true)));
            out.rules.push(RuleEntry {
                path,
                rule,
                merge_system_rule,
            });
        }
    }
    if let Some(excl_node) = top.get("exclude") {
        for (i, item) in seq(&cx, excl_node, "exclude")?.iter().enumerate() {
            let pat = rel_glob(&cx, item, &index("exclude", i))?;
            out.exclude.push(pat.to_owned());
        }
    }
    Ok(out)
}

pub fn expand_braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_owned()];
    };
    let Some(rel_close) = pattern[open..].find('}') else {
        return vec![pattern.to_owned()];
    };
    let close = open + rel_close;
    let prefix = &pattern[..open];
    let suffix = &pattern[close + 1..];
    let mut out = Vec::new();
    for opt in pattern[open + 1..close].split(',') {
        for tail in expand_braces(suffix) {
            out.push(format!("{prefix}{opt}{tail}"));
        }
    }
    out
}

pub fn glob_match(pattern: &str, path: &str) -> bool {
    let norm_path = path.trim_start_matches("./").to_ascii_lowercase();
    for expanded in expand_braces(pattern) {
        let norm_pat = expanded.trim_start_matches("./").to_ascii_lowercase();
        let pat_segs: Vec<&str> = norm_pat.split('/').filter(|s| !s.is_empty()).collect();
        let path_segs: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();
        if match_segments(&pat_segs, &path_segs) {
            return true;
        }
    }
    false
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    match (pat.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            match_segments(&pat[1..], path) || (!path.is_empty() && match_segments(pat, &path[1..]))
        }
        (Some(p), Some(s)) => {
            match_single(p.as_bytes(), s.as_bytes()) && match_segments(&pat[1..], &path[1..])
        }
        _ => false,
    }
}

fn match_single(pat: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_i) = (None, 0usize);
    while ti < text.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            match_i = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            match_i += 1;
            ti = match_i;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

fn match_builtin<'a, F>(path: &str, load_builtin: &F) -> Option<(String, String, String)>
where
    F: Fn(&str) -> Option<&'a [u8]>,
{
    for rule in BUILTIN_RULES {
        for pat in rule.patterns {
            if glob_match(pat, path) {
                let bytes = load_builtin(rule.asset_path)?;
                let body = String::from_utf8_lossy(bytes).trim_end().to_owned();
                if body.is_empty() {
                    return None;
                }
                return Some((rule.id.to_owned(), (*pat).to_owned(), body));
            }
        }
    }
    None
}

fn resolve_file<'a, F>(
    path: &str,
    repo_rules: &[RuleEntry],
    profile_rules: &[RuleEntry],
    load_builtin: &F,
) -> Option<(String, String, String, String)>
where
    F: Fn(&str) -> Option<&'a [u8]>,
{
    for (source, entries) in [("repo", repo_rules), ("profile", profile_rules)] {
        for entry in entries {
            if glob_match(&entry.path, path) {
                let mut body = entry.rule.trim_end().to_owned();
                let mut rule_id = format!("{source}:{}", entry.path);
                if entry.merge_system_rule
                    && let Some((builtin_id, _, builtin_body)) = match_builtin(path, load_builtin)
                {
                    body.push_str("\n\n");
                    body.push_str(&builtin_body);
                    rule_id = format!("{rule_id}+{builtin_id}");
                }
                return Some((rule_id, source.to_owned(), entry.path.clone(), body));
            }
        }
    }
    match_builtin(path, load_builtin).map(|(id, pat, body)| (id, "builtin".to_owned(), pat, body))
}

pub fn canonical_rule_config_sha256<'a, F>(
    repo_rules: &[RuleEntry],
    profile_rules: &[RuleEntry],
    load_builtin: &F,
) -> String
where
    F: Fn(&str) -> Option<&'a [u8]>,
{
    let mut parts: Vec<J> = Vec::new();
    for (layer, entries) in [("repo", repo_rules), ("profile", profile_rules)] {
        for entry in entries {
            parts.push(serde_json::json!({
                "layer": layer,
                "path": entry.path,
                "rule": entry.rule,
                "merge_system_rule": entry.merge_system_rule,
            }));
        }
    }
    for rule in BUILTIN_RULES {
        if let Some(bytes) = load_builtin(rule.asset_path) {
            parts.push(serde_json::json!({
                "layer": "builtin",
                "id": rule.id,
                "patterns": rule.patterns,
                "body_sha256": crate::sha256_hex(bytes),
            }));
        }
    }
    crate::canonical_digest(&J::Array(parts))
}

pub fn resolve<'a, F>(
    files: &[String],
    repo_rules: &[RuleEntry],
    profile_rules: &[RuleEntry],
    load_builtin: F,
) -> ResolvedRuleSet
where
    F: Fn(&str) -> Option<&'a [u8]>,
{
    type RuleKey = (String, String, String, String);
    let mut grouped: Vec<(RuleKey, Vec<String>)> = Vec::new();
    for file in files {
        let Some((rule_id, source, pattern, body)) =
            resolve_file(file, repo_rules, profile_rules, &load_builtin)
        else {
            continue;
        };
        let key = (source, rule_id, pattern, body);
        if let Some((_, list)) = grouped.iter_mut().find(|(k, _)| *k == key) {
            list.push(file.clone());
        } else {
            grouped.push((key, vec![file.clone()]));
        }
    }
    af_core::sort::ord(&mut grouped);
    let groups = grouped
        .into_iter()
        .map(|((source, rule_id, pattern, body), mut matched)| {
            af_core::sort::ord(&mut matched);
            matched.dedup();
            RuleGroup {
                rule_id,
                source,
                pattern,
                body,
                files: matched,
            }
        })
        .collect();
    let rule_config_sha256 = canonical_rule_config_sha256(repo_rules, profile_rules, &load_builtin);
    ResolvedRuleSet {
        groups,
        rule_config_sha256,
    }
}

pub fn render_rules_block(resolved: &ResolvedRuleSet) -> Option<String> {
    if resolved.groups.is_empty() {
        return None;
    }
    let mut out = format!(
        "\n## File-Specific Review Rules (rule_config_sha256: {})\n",
        resolved.rule_config_sha256
    );
    for group in &resolved.groups {
        out.push_str(&format!(
            "\n### Rule `{}` (source: {}, pattern: `{}`)\nFiles: {}\n\n{}\n",
            group.rule_id,
            group.source,
            group.pattern,
            group.files.join(", "),
            group.body
        ));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_loader(path: &str) -> Option<&'static [u8]> {
        match path {
            "templates/_shared/review/rules/rust.md" => Some(b"RUST_RULE_BODY\n"),
            "templates/_shared/review/rules/typescript.md" => Some(b"TS_RULE_BODY\n"),
            "templates/_shared/review/rules/python.md" => Some(b"PY_RULE_BODY\n"),
            _ => None,
        }
    }

    #[test]
    fn glob_and_brace_expansion_match_case_insensitively() {
        assert!(glob_match("**/*.{ts,tsx,js}", "app/src/App.TSX"));
        assert!(glob_match("**/*.rs", "crates/af-cli/src/review.rs"));
        assert!(glob_match("**/build.gradle*", "screen/build.gradle.kts"));
        assert!(!glob_match("**/*.rs", "src/App.tsx"));
    }

    #[test]
    fn clean_base_harness_rust_only_diff_injects_only_rust_rule() {
        let files = vec![
            "crates/af-cli/src/review.rs".to_owned(),
            "crates/af-core/src/record.rs".to_owned(),
            "README.md".to_owned(),
        ];
        let res = resolve(&files, &[], &[], fake_loader);
        assert_eq!(res.groups.len(), 1);
        assert_eq!(res.groups[0].rule_id, "rust");
        assert_eq!(res.groups[0].source, "builtin");
        assert_eq!(res.groups[0].body, "RUST_RULE_BODY");
        assert_eq!(
            res.groups[0].files,
            vec![
                "crates/af-cli/src/review.rs".to_owned(),
                "crates/af-core/src/record.rs".to_owned()
            ]
        );
        let rendered = render_rules_block(&res).expect("rendered");
        assert!(rendered.contains("RUST_RULE_BODY"));
        assert!(!rendered.contains("TS_RULE_BODY"));
        assert!(!rendered.contains("PY_RULE_BODY"));
    }

    #[test]
    fn layered_precedence_and_merge_system_rule_work_deterministically() {
        let repo = vec![RuleEntry {
            path: "crates/af-cli/src/review.rs".to_owned(),
            rule: "REPO_REVIEW_RULE".to_owned(),
            merge_system_rule: true,
        }];
        let profile = vec![RuleEntry {
            path: "**/*.rs".to_owned(),
            rule: "PROFILE_RUST_RULE".to_owned(),
            merge_system_rule: false,
        }];
        let files = vec![
            "crates/af-cli/src/review.rs".to_owned(),
            "crates/af-core/src/lib.rs".to_owned(),
        ];
        let res = resolve(&files, &repo, &profile, fake_loader);
        assert_eq!(res.groups.len(), 2);
        let repo_group = res
            .groups
            .iter()
            .find(|g| g.source == "repo")
            .expect("repo group");
        assert!(repo_group.body.contains("REPO_REVIEW_RULE"));
        assert!(repo_group.body.contains("RUST_RULE_BODY"));
        assert_eq!(repo_group.files, vec!["crates/af-cli/src/review.rs"]);
        let prof_group = res
            .groups
            .iter()
            .find(|g| g.source == "profile")
            .expect("profile group");
        assert_eq!(prof_group.body, "PROFILE_RUST_RULE");
        assert_eq!(prof_group.files, vec!["crates/af-core/src/lib.rs"]);

        let res2 = resolve(&files, &repo, &profile, fake_loader);
        assert_eq!(res.rule_config_sha256, res2.rule_config_sha256);
    }

    #[test]
    fn repo_rules_yaml_rejects_unknown_keys() {
        let good = b"rules:\n  - path: \"crates/**/*.rs\"\n    rule: \"Check locks\"\n    merge_system_rule: true\nexclude:\n  - \"vendor/**\"\n";
        let parsed = parse_repo_rules(REPO_RULES_REL, good).expect("valid");
        assert_eq!(parsed.rules.len(), 1);
        assert!(parsed.rules[0].merge_system_rule);
        assert_eq!(parsed.exclude, vec!["vendor/**"]);

        let bad = b"rules:\n  - path: \"**/*.rs\"\n    rule: \"ok\"\n    bogus: 1\n";
        assert!(parse_repo_rules(REPO_RULES_REL, bad).is_err());
    }

    #[test]
    fn select_review_angles_matches_globs_terms_and_deduplicates_generalist() {
        let profile = serde_json::json!({
            "review_angles": [
                {"id": "correctness", "prompt": "templates/_shared/review/correctness.md"},
                {"id": "security", "prompt": "prompts/security.md", "path_globs": ["crates/af-sandbox/**"]},
                {"id": "concurrency", "prompt": "prompts/concurrency.md", "task_terms": ["lock", "deadlock"]},
                {"id": "always", "prompt": "prompts/always.md"},
                {"id": "ui", "prompt": "prompts/ui.md", "path_globs": ["apps/web/**"]}
            ]
        });
        let all = profile_review_angles(&profile);
        let paths = vec!["crates/af-sandbox/src/lib.rs".to_owned()];
        let selected = select_review_angles(&all, &paths, "S1 verify lock ordering");
        let ids: Vec<&str> = selected.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["security", "concurrency", "always"]);
    }
}
