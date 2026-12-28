use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::improvement_collectors::coding_signals::{
    CodeFileContent, SIGNAL_DEAD_OR_UNWIRED_SURFACES,
};
use crate::improvement_collectors::scope_guard::{
    ARTIFACT_EXTENSIONS, ScopeFile, ScopeGuard, has_extension, normalize_relative_path,
};
use crate::improvement_collectors::{
    CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength, ImpactLevel,
    ImprovementScope, RawCandidate, SignalFamily, SignalOutcome, SignalStatus,
};

pub fn dedup_evidence_by_reference(refs: Vec<EvidenceRef>) -> Vec<EvidenceRef> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for ev in refs {
        if seen.insert(ev.reference.clone()) {
            out.push(ev);
        }
    }
    out
}

pub fn is_non_blank_id(raw: &str) -> bool {
    !raw.trim().is_empty()
}

pub fn contains_word_token(haystack: &str, token: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|part| part.eq_ignore_ascii_case(token))
}

pub fn is_ci_or_test_signature(sig: &str) -> bool {
    ["test", "tests", "build", "ci", "compile", "compiler"]
        .iter()
        .any(|tok| contains_word_token(sig, tok))
}

pub fn binds_to_scoped_code_path(
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    candidate_texts: &[&str],
) -> bool {
    if guard.scope() != ImprovementScope::Mixed {
        return true;
    }
    if scoped_paths.is_empty() {
        return false;
    }
    for text in candidate_texts {
        for raw_token in text
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '[' | ']'))
        {
            let trimmed = raw_token.trim_matches(|c: char| matches!(c, '\'' | '"' | '`'));
            if trimmed.is_empty() {
                continue;
            }
            let path_part = match trimmed.rsplit_once(':') {
                Some((p, suffix))
                    if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) =>
                {
                    p
                }
                _ => trimmed,
            };
            if let Some(norm) = normalize_relative_path(path_part)
                && guard.allows_code_file(&norm)
                && scoped_paths.contains(norm.as_str())
            {
                return true;
            }
        }
    }
    false
}

pub fn normalize_error_signature(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(96));
    let mut chars_kept = 0usize;
    for ch in raw.trim().chars().flat_map(char::to_lowercase) {
        if chars_kept >= 64 {
            break;
        }
        if ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == ':' {
            out.push(ch);
            chars_kept += 1;
        } else if ch.is_whitespace() && !out.is_empty() && !out.ends_with('_') {
            out.push('_');
            chars_kept += 1;
        }
    }
    out.trim_matches('_').to_string()
}

pub fn slugify(raw: &str) -> String {
    let trimmed = raw.trim();
    let has_non_ascii = !trimmed.is_ascii();
    let mut out = String::new();
    for ch in trimmed.chars().take(40) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let ascii_slug = out.trim_matches('-').to_string();
    if has_non_ascii {
        let hash = fnv1a_32(trimmed.as_bytes());
        if ascii_slug.is_empty() {
            format!("u-{hash:08x}")
        } else {
            format!("{ascii_slug}-{hash:08x}")
        }
    } else if ascii_slug.is_empty() {
        "item".to_string()
    } else {
        ascii_slug
    }
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub fn is_arch_suppression_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with("#[allow(")
        || trimmed.starts_with("#[ignore")
        || trimmed.contains("eslint-disable")
        || trimmed.contains("@ts-ignore")
        || trimmed.contains("@ts-nocheck")
    {
        return true;
    }
    trimmed.starts_with("unsafe ") || trimmed.contains(" unsafe {")
}

pub fn is_test_path(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.contains("_test.")
        || lower.contains(".test.")
        || lower.contains(".spec.")
}

pub fn is_entrypoint_or_test(rel_path: &str) -> bool {
    if is_test_path(rel_path) {
        return true;
    }
    let file_name = Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        file_name.as_str(),
        "main.rs"
            | "lib.rs"
            | "mod.rs"
            | "index.ts"
            | "index.tsx"
            | "index.js"
            | "index.jsx"
            | "__init__.py"
            | "main.py"
            | "main.go"
    )
}

pub fn is_tautological_test_line(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("assert!(true)")
        || compact.contains("assert_eq!(true,true)")
        || compact.contains("assert_eq!(1,1)")
        || compact.contains("expect(true).toBe(true)")
        || compact.contains("expect(1).toBe(1)")
        || compact == "#[ignore]"
        || compact.starts_with("#[ignore=")
}

pub fn extract_private_helper_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("fn ") {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && rest[name.len()..].starts_with('(') {
            return Some(name);
        }
    }
    if let Some(rest) = trimmed.strip_prefix("function ") {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && rest[name.len()..].starts_with('(') {
            return Some(name);
        }
    }
    None
}

pub fn mentions_identifier(text: &str, ident: &str) -> bool {
    count_identifier_occurrences(text, ident) > 0
}

pub fn count_identifier_occurrences(text: &str, ident: &str) -> usize {
    if ident.is_empty() {
        return 0;
    }
    let bytes = text.as_bytes();
    let needle = ident.as_bytes();
    let mut count = 0usize;
    let mut pos = 0usize;
    while pos + needle.len() <= bytes.len() {
        if let Some(found) = bytes[pos..].windows(needle.len()).position(|w| w == needle) {
            let start = pos + found;
            let end = start + needle.len();
            let before_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
            let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
            if before_ok && after_ok {
                count += 1;
            }
            pos = end;
        } else {
            break;
        }
    }
    count
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn filter_artifact_files(guard: &ScopeGuard) -> Vec<ScopeFile> {
    guard
        .walk_code_and_artifacts()
        .files
        .into_iter()
        .filter(|f| has_extension(&f.rel_path, ARTIFACT_EXTENSIONS))
        .collect()
}

pub fn check_dead_or_unwired_surfaces(
    code_files: &[CodeFileContent],
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut unreferenced_refs = Vec::new();
    let mut module_count = 0usize;
    let mut helper_count = 0usize;

    for (idx, file) in code_files.iter().enumerate() {
        if is_entrypoint_or_test(&file.rel_path) {
            continue;
        }
        let Some(stem) = Path::new(&file.rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
        else {
            continue;
        };
        if stem.len() < 3 {
            continue;
        }
        let referenced_elsewhere = code_files
            .iter()
            .enumerate()
            .any(|(other_idx, other)| other_idx != idx && mentions_identifier(&other.text, stem));
        if !referenced_elsewhere && code_files.len() >= 2 {
            module_count += 1;
            unreferenced_refs.push(EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: format!("{}:1", file.rel_path),
                detail: Some(format!("허용 범위 내 미참조 모듈 '{stem}'")),
            });
        }
    }

    for file in code_files {
        if is_test_path(&file.rel_path) {
            continue;
        }
        for (line_idx, line) in file.text.lines().enumerate() {
            if let Some(fn_name) = extract_private_helper_name(line) {
                if fn_name.len() < 4
                    || matches!(
                        fn_name.as_str(),
                        "main" | "new" | "default" | "drop" | "fmt"
                    )
                {
                    continue;
                }
                let occurrences = count_identifier_occurrences(&file.text, &fn_name);
                let cross_file = code_files.iter().any(|other| {
                    other.rel_path != file.rel_path && mentions_identifier(&other.text, &fn_name)
                });
                if occurrences <= 1 && !cross_file {
                    helper_count += 1;
                    unreferenced_refs.push(EvidenceRef {
                        kind: EvidenceKind::FileLine,
                        reference: format!("{}:{}", file.rel_path, line_idx + 1),
                        detail: Some(format!("미참조 비공개 함수 '{fn_name}'")),
                    });
                }
            }
        }
    }

    let total = module_count + helper_count;
    let mut candidates = Vec::new();
    if total > 0 {
        candidates.push(RawCandidate {
            id: "coding-dead-unwired-surfaces".to_string(),
            signal_key: SIGNAL_DEAD_OR_UNWIRED_SURFACES.to_string(),
            scope: CandidateScope::Coding,
            title: "허용 범위 내 미참조 모듈·도우미 정리 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: ImpactLevel::Medium,
            recurrence_count: total,
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: unreferenced_refs.into_iter().take(6).collect(),
            summary: format!(
                "미참조 모듈 {module_count}건, 미참조 비공개 함수 {helper_count}건 확인"
            ),
            verification:
                "범위 밖 호출부까지 검색해 실제 사용처 0건을 확인한 뒤 삭제·배선 여부를 결정합니다."
                    .to_string(),
            rollback: "제거 PR을 되돌려 복원합니다.".to_string(),
            refutation_note: "허용된 코드 파일 집합 안에서 식별자 참조 횟수를 확인했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("unreferencedModuleCount".to_string(), module_count as f64);
    metrics.insert("unreferencedHelperCount".to_string(), helper_count as f64);

    let signal = SignalOutcome {
        key: SIGNAL_DEAD_OR_UNWIRED_SURFACES.to_string(),
        family: SignalFamily::Coding,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!("미참조 모듈 {module_count}건, 비공개 함수 {helper_count}건 확인"),
    };
    (signal, candidates)
}
