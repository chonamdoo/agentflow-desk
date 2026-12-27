use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus};
use crate::lexer::{Language, LexedFile, lex_source};
use crate::repo_guards::{RepoGuardRule, walk_dir_skipping};
use crate::rules::{is_gpui_ui_crate_src_path, is_test_path};
use crate::text::{is_word_end, is_word_start, parallel_flat_map_try};

pub const NOT_BUILT_ZERO_RULE: &str = "ADR-0027-NOT-BUILT-ZERO";
pub const G1_PENDING_ZERO_RULE: &str = "ADR-0029-G1-PENDING-ZERO";
pub const G3_PENDING_ZERO_RULE: &str = "ADR-0029-G3-PENDING-ZERO";
pub const VERTICAL_SLICE_DOD_RULE: &str = "ADR-0029-VERTICAL-SLICE-DOD";
pub const CLASS_AB_BOUNDARY_RULE: &str = "ADR-0002-CLASS-A-B-BOUNDARY";
pub const CLASS_B_UNSHIP_RULE: &str = "ADR-0002-CLASS-B-UNSHIP-TRIGGER";

pub const CAPABILITY_DIR_REL: &str = "server-rs/crates/af-desk-server/src/capability";
pub const G1_PENDING_PATH: &str = "tools/g1-wiring-pending.txt";
pub const G3_PENDING_PATH: &str = "tools/g3-settings-pending.txt";

const CLASS_A_CORE_PREFIXES: &[&str] = &[
    "server-rs/crates/af-desk-db/src/",
    "server-rs/crates/af-desk-db-core/src/",
    "server-rs/crates/af-desk-db-usage/src/",
    "server-rs/crates/af-factory-core/src/",
    "server-rs/crates/af-protocol/src/",
    "server-rs/crates/af-redact/src/",
    "server-rs/crates/af-arch-lint/src/",
];

const CLASS_B_MODULE_IMPORTS: &[&str] = &["mcp_schema_compat", "triangulation", "oncall_repro"];

const WALK_SKIP: &[&str] = &["target", ".git", "node_modules", "dist"];

pub fn check_capability_not_built_diff(
    file_diff: &FileDiff,
    content: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    if file_diff.status == FileStatus::Deleted || file_diff.is_binary {
        return;
    }
    let Some(path) = file_diff.new_path.as_deref() else {
        return;
    };
    if !is_capability_rs_path(path) {
        return;
    }
    let added = file_diff.added_line_numbers();
    if added.is_empty() {
        return;
    }
    let synth;
    let src = match content {
        Some(text) => text,
        None => {
            synth = file_diff.synthesize_content();
            if synth.is_empty() {
                return;
            }
            &synth
        }
    };
    check_capability_not_built_in_source(path, src, Some(&added), NOT_BUILT_ZERO_RULE, violations);
}

pub fn check_capability_not_built_repo(
    repo_root: &Path,
    rule: &'static str,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let cap_dir = repo_root.join(CAPABILITY_DIR_REL);
    if !cap_dir.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(&cap_dir)
        .map_err(|err| format!("failed to read {CAPABILITY_DIR_REL}: {err}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("failed to read {CAPABILITY_DIR_REL} entry: {err}"))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let full = entry.path();
        let meta = fs::symlink_metadata(&full)
            .map_err(|err| format!("failed to stat {}: {err}", full.display()))?;
        let rel = full
            .strip_prefix(repo_root)
            .unwrap_or(&full)
            .to_string_lossy()
            .replace('\\', "/");
        if meta.file_type().is_symlink() {
            if rel.ends_with(".rs") {
                violations.push(Violation {
                    rule,
                    path: rel,
                    line: 1,
                    message: "symlink inside capability directory is forbidden".to_string(),
                });
            }
            continue;
        }
        if !meta.file_type().is_file() || !rel.ends_with(".rs") {
            continue;
        }
        let src =
            fs::read_to_string(&full).map_err(|err| format!("failed to read {rel}: {err}"))?;
        check_capability_not_built_in_source(&rel, &src, None, rule, violations);
    }
    Ok(())
}

fn is_capability_rs_path(path: &str) -> bool {
    path.starts_with("server-rs/crates/af-desk-server/src/capability/")
        && path.ends_with(".rs")
        && !is_test_path(path)
}

fn check_capability_not_built_in_source(
    path: &str,
    src: &str,
    only_lines: Option<&BTreeSet<usize>>,
    rule: &'static str,
    violations: &mut Vec<Violation>,
) {
    let lexed = lex_source(Language::Rust, src);
    let code = &lexed.code_no_strings;
    let mut reported = BTreeSet::new();

    for offset in find_state_not_built_offsets(code) {
        let line_no = lexed.line_of_offset(offset);
        if lexed.is_line_in_test(line_no)
            || only_lines.is_some_and(|set| !set.contains(&line_no))
            || !reported.insert(line_no)
        {
            continue;
        }
        violations.push(Violation {
            rule,
            path: path.to_string(),
            line: line_no,
            message: "`not_built` capability state is forbidden (NotBuilt == 0 ratchet, ADR-0027)"
                .to_string(),
        });
    }
}

fn find_state_not_built_offsets(code: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(next_i) = match_keyword_seq(code, i, &["state", ":", "not_built"]) {
            hits.push(i);
            i = next_i;
            continue;
        }
        if let Some(next_i) = match_keyword_seq(code, i, &["fn", "not_built"]) {
            hits.push(i);
            i = next_i;
            continue;
        }
        if let Some(next_i) = match_keyword_seq(
            code,
            i,
            &[
                "State",
                "::",
                "Unavailable",
                "(",
                "Reason",
                "::",
                "NotBuilt",
            ],
        ) {
            hits.push(i);
            i = next_i;
            continue;
        }
        i += 1;
    }
    hits
}

fn match_keyword_seq(code: &str, start: usize, tokens: &[&str]) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut pos = start;
    for (idx, tok) in tokens.iter().enumerate() {
        if idx > 0 {
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
        }
        let tbytes = tok.as_bytes();
        if pos + tbytes.len() > bytes.len() || &bytes[pos..pos + tbytes.len()] != tbytes {
            return None;
        }
        let is_word = tbytes
            .first()
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if is_word && (!is_word_start(bytes, pos) || !is_word_end(bytes, pos + tbytes.len())) {
            return None;
        }
        pos += tbytes.len();
    }
    Some(pos)
}

pub fn check_g3_pending_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    for file_diff in file_diffs {
        let touches_g3 = [&file_diff.old_path, &file_diff.new_path]
            .into_iter()
            .any(|p| p.as_deref() == Some(G3_PENDING_PATH));
        if !touches_g3 {
            continue;
        }
        if file_diff.is_binary {
            violations.push(Violation {
                rule: G3_PENDING_ZERO_RULE,
                path: G3_PENDING_PATH.to_string(),
                line: 1,
                message:
                    "tools/g3-settings-pending.txt must stay an empty text file (G3 pending == 0)"
                        .to_string(),
            });
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(Violation {
                rule: G3_PENDING_ZERO_RULE,
                path: G3_PENDING_PATH.to_string(),
                line: 1,
                message: "tools/g3-settings-pending.txt may not be deleted (ADR-0029)".to_string(),
            }),
            FileStatus::Renamed => violations.push(Violation {
                rule: G3_PENDING_ZERO_RULE,
                path: G3_PENDING_PATH.to_string(),
                line: 1,
                message: "tools/g3-settings-pending.txt may not be renamed (ADR-0029)".to_string(),
            }),
            FileStatus::Added | FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('#') {
                        violations.push(Violation {
                            rule: G3_PENDING_ZERO_RULE,
                            path: G3_PENDING_PATH.to_string(),
                            line,
                            message: format!(
                                "g3-settings-pending.txt must remain empty (G3 pending == 0); found `{trimmed}`"
                            ),
                        });
                    }
                }
            }
        }
    }
}

pub fn check_pending_file_zero(
    repo_root: &Path,
    rel_path: &str,
    rule: &'static str,
    required_to_exist: bool,
    violations: &mut Vec<Violation>,
) {
    let full = repo_root.join(rel_path);
    match fs::symlink_metadata(&full) {
        Ok(meta) if meta.file_type().is_symlink() => {
            violations.push(Violation {
                rule,
                path: rel_path.to_string(),
                line: 1,
                message: format!("{rel_path} must not be a symlink"),
            });
            return;
        }
        Ok(meta) if !meta.file_type().is_file() => {
            violations.push(Violation {
                rule,
                path: rel_path.to_string(),
                line: 1,
                message: format!("{rel_path} is not a regular file"),
            });
            return;
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if required_to_exist {
                violations.push(Violation {
                    rule,
                    path: rel_path.to_string(),
                    line: 1,
                    message: format!("required pending list {rel_path} is missing"),
                });
            }
            return;
        }
        Err(err) => {
            violations.push(Violation {
                rule,
                path: rel_path.to_string(),
                line: 1,
                message: format!("failed to stat {rel_path}: {err}"),
            });
            return;
        }
    }
    let content = match fs::read_to_string(&full) {
        Ok(text) => text,
        Err(err) => {
            violations.push(Violation {
                rule,
                path: rel_path.to_string(),
                line: 1,
                message: format!("failed to read {rel_path}: {err}"),
            });
            return;
        }
    };
    for (idx, raw_line) in content.lines().enumerate() {
        let trimmed = raw_line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            violations.push(Violation {
                rule,
                path: rel_path.to_string(),
                line: idx + 1,
                message: format!("{rel_path} must have 0 pending entries; found `{trimmed}`"),
            });
        }
    }
}

pub fn check_vertical_slice_dod(
    loaded_files: &[(&FileDiff, Option<&str>)],
    violations: &mut Vec<Violation>,
) {
    let mut triggering: Vec<(&str, usize)> = Vec::new();
    let mut has_real_journey_or_e2e = false;

    for (file_diff, content) in loaded_files {
        if file_diff.status == FileStatus::Deleted || file_diff.is_binary {
            continue;
        }
        let Some(path) = file_diff.new_path.as_deref() else {
            continue;
        };
        let added = file_diff.added_line_numbers();
        if added.is_empty() {
            continue;
        }

        if is_qualifying_journey_or_e2e(path, file_diff, *content, &added) {
            has_real_journey_or_e2e = true;
            continue;
        }

        if let Some(first_line) =
            first_user_facing_ui_or_route_line(path, file_diff, *content, &added)
        {
            triggering.push((path, first_line));
        }
    }

    if !triggering.is_empty() && !has_real_journey_or_e2e {
        for (path, line) in triggering {
            violations.push(Violation {
                rule: VERTICAL_SLICE_DOD_RULE,
                path: path.to_string(),
                line,
                message: "user-facing UI or route PR must include non-mocked af-journey-runner, e2e/, or desk-gpui/tests real-server journey (spawns af-desk-server) coverage (ADR-0029 G4 / REVIEW.md §8)".to_string(),
            });
        }
    }
}

fn first_user_facing_ui_or_route_line(
    path: &str,
    file_diff: &FileDiff,
    content: Option<&str>,
    added_lines: &BTreeSet<usize>,
) -> Option<usize> {
    if is_test_path(path) {
        return None;
    }

    let is_web_ui = (path.starts_with("app/apps/web/src/routes/")
        && (path.ends_with(".tsx") || path.ends_with(".ts")))
        || (path.starts_with("app/apps/web/src/components/")
            && !path.starts_with("app/apps/web/src/components/ui/")
            && path.ends_with(".tsx"));

    let is_gpui_ui = is_gpui_ui_crate_src_path(path) && !is_gpui_exempt_file(path);

    let is_mobile_ui = (path.starts_with("mobile/android/app/src/main/") && path.ends_with(".kt"))
        || (path.starts_with("mobile/ios/AgentFlowApp/") && path.ends_with(".swift"));

    let is_server_route = path == "server-rs/crates/af-desk-server/src/routes_wave0.rs"
        || (path.starts_with("server-rs/crates/af-desk-server/src/routes_batch")
            && path.ends_with(".rs")
            && !path.ends_with("/tests.rs")
            && !path.contains("/tests/"))
        || (path.starts_with("server-rs/crates/af-desk-server/src/")
            && !path.starts_with("server-rs/crates/af-desk-server/src/capability/")
            && path.ends_with(".rs")
            && !path.ends_with("/tests.rs")
            && file_diff
                .added_lines()
                .into_iter()
                .any(|(_, text)| text.contains("\"/api/") || text.contains("\"/ws/")));

    if !is_web_ui && !is_gpui_ui && !is_mobile_ui && !is_server_route {
        return None;
    }

    if path.ends_with(".rs") {
        let synth;
        let src: &str = match content {
            Some(text) => text,
            None => {
                synth = file_diff.synthesize_content();
                &synth
            }
        };
        let lexed = lex_source(Language::Rust, src);
        for &line_no in added_lines {
            if lexed.is_line_in_test(line_no) {
                continue;
            }
            if let Some(view) = lexed.line_view(line_no) {
                let trimmed = view.code_only.trim();
                if !trimmed.is_empty() && !trimmed.starts_with("use ") {
                    return Some(line_no);
                }
            }
        }
        return None;
    }

    for (line_no, text) in file_diff.added_lines() {
        let trimmed = text.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("import ") {
            return Some(line_no);
        }
    }
    None
}

fn is_gpui_exempt_file(path: &str) -> bool {
    if path.starts_with("experiments/desk-gpui/crates/desk-gpui/src/gallery/")
        || path.starts_with("experiments/desk-gpui/crates/desk-gpui/src/ui_components/")
    {
        return true;
    }
    matches!(
        path,
        "experiments/desk-gpui/crates/desk-gpui/src/theme.rs"
            | "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/generated_spacing.rs"
            | "experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/generated_tokens.rs"
            | "experiments/desk-gpui/crates/desk-ui-kit/src/generated_tokens.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/design_tokens.rs"
            | "experiments/desk-gpui/crates/desk-ui-kit/src/design_tokens.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/icons.rs"
            | "experiments/desk-gpui/crates/desk-ui-kit/src/icons.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/bot_avatars.rs"
            | "experiments/desk-gpui/crates/desk-ui-kit/src/bot_avatars.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/cli.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/backend.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/bench.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/server_host.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/remote_attach.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/chat_transport.rs"
    )
}

fn is_qualifying_journey_or_e2e(
    path: &str,
    file_diff: &FileDiff,
    content: Option<&str>,
    added_lines: &BTreeSet<usize>,
) -> bool {
    let is_journey_runner =
        path.starts_with("server-rs/crates/af-journey-runner/") && path.ends_with(".rs");
    let is_server_e2e = path.starts_with("server-rs/crates/af-desk-server/tests/")
        && path.ends_with(".rs")
        && (path.contains("e2e")
            || path.contains("journey")
            || content.is_some_and(|c| c.contains("af_journey_runner")));
    let is_gpui_real_e2e = path.starts_with("experiments/desk-gpui/crates/desk-protocol/tests/")
        && path.ends_with(".rs")
        && (path.contains("real_server_e2e") || path.contains("journey"));
    let is_gpui_ui_real_server = is_gpui_ui_real_server_journey(path, content);
    let is_web_e2e =
        path.starts_with("app/apps/web/e2e/") && (path.ends_with(".ts") || path.ends_with(".tsx"));
    let is_mobile_e2e = (path.starts_with("mobile/android/") && path.contains("/e2e/"))
        || (path.starts_with("mobile/ios/") && path.contains("/UITests/"));

    if !is_journey_runner
        && !is_server_e2e
        && !is_gpui_real_e2e
        && !is_gpui_ui_real_server
        && !is_web_e2e
        && !is_mobile_e2e
    {
        return false;
    }

    let mut has_non_comment_code = false;
    for (line_no, text) in file_diff.added_lines() {
        if !added_lines.contains(&line_no) {
            continue;
        }
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        if contains_mocked_own_server_marker(trimmed) || is_skipped_test_marker(trimmed) {
            return false;
        }
        has_non_comment_code = true;
    }
    has_non_comment_code
}

fn is_gpui_ui_real_server_journey(path: &str, content: Option<&str>) -> bool {
    let Some(name) = path.strip_prefix("experiments/desk-gpui/crates/desk-gpui/tests/") else {
        return false;
    };
    if name.contains('/')
        || !name.ends_with(".rs")
        || !(name.contains("real_server") || name.contains("journey") || name.contains("e2e"))
    {
        return false;
    }
    let Some(src) = content else {
        return false;
    };
    let code = lex_source(Language::Rust, src).code_only;
    (code.contains("AF_DESK_SERVER_BIN") || code.contains("af-desk-server"))
        && code.contains("Command::new")
        && code.contains(".spawn(")
        && !contains_mocked_own_server_marker(&code)
        && !is_skipped_test_marker(&code)
}

fn contains_mocked_own_server_marker(line: &str) -> bool {
    line.contains("MockServerState")
        || line.contains("MockURLProtocol")
        || line.contains("FakeRepo")
        || line.contains("mock_server")
}

fn is_skipped_test_marker(line: &str) -> bool {
    line.contains("#[ignore") || line.contains("test.skip") || line.contains("it.skip")
}

pub fn check_class_ab_and_unship_diff(
    loaded_files: &[(&FileDiff, Option<&str>)],
    violations: &mut Vec<Violation>,
) {
    let mut new_class_b_toggle_files: Vec<(&str, usize)> = Vec::new();

    for (file_diff, content) in loaded_files {
        if file_diff.status == FileStatus::Deleted || file_diff.is_binary {
            continue;
        }
        let Some(path) = file_diff.new_path.as_deref() else {
            continue;
        };
        if is_test_path(path) || path.starts_with("server-rs/crates/af-adr-lint/") {
            continue;
        }
        let added = file_diff.added_line_numbers();
        if added.is_empty() {
            continue;
        }
        let Some(language) = Language::from_path(path) else {
            continue;
        };
        let synth;
        let src: &str = match *content {
            Some(text) => text,
            None => {
                synth = file_diff.synthesize_content();
                &synth
            }
        };
        if is_class_a_core_path(path) {
            if !src.contains("AFDESK_B_OFF")
                && !src.contains("AF_B_OFF")
                && !src.contains("CLASS_B_OFF_ENV")
                && !src.contains("class_b")
                && !CLASS_B_MODULE_IMPORTS.iter().any(|m| src.contains(m))
            {
                continue;
            }
            let lexed = lex_source(language, src);
            for &line_no in &added {
                if lexed.is_line_in_test(line_no) {
                    continue;
                }
                if let Some(view) = lexed.line_view(line_no)
                    && line_violates_class_a_isolation(&view.code_only)
                {
                    violations.push(Violation {
                        rule: CLASS_AB_BOUNDARY_RULE,
                        path: path.to_string(),
                        line: line_no,
                        message: "Class A core module must never reference Class B toggles or modules (ADR-0002 §2.3)".to_string(),
                    });
                }
            }
            continue;
        }

        if path.contains("diagnostics-drawer") || path.contains("diagnostics_drawer") {
            continue;
        }

        let name_marks_class_b =
            file_diff.status == FileStatus::Added && file_name_marks_class_b(path);
        if !name_marks_class_b
            && !src.contains("CLASS_B_OFF_ENV")
            && !src.contains("AFDESK_B_OFF")
            && !src.contains("AF_B_OFF")
            && !src.contains("class_b")
            && !src.contains("ClassB")
        {
            continue;
        }
        let lexed = lex_source(language, src);

        let mut first_class_b_line: Option<usize> = None;
        let mut introduces_toggle_or_mod = false;

        if name_marks_class_b {
            first_class_b_line = added.iter().copied().next();
            introduces_toggle_or_mod = true;
        }

        for &line_no in &added {
            if lexed.is_line_in_test(line_no) {
                continue;
            }
            let Some(view) = lexed.line_view(line_no) else {
                continue;
            };
            if line_introduces_class_b(&view.code_only) {
                if first_class_b_line.is_none() {
                    first_class_b_line = Some(line_no);
                }
                introduces_toggle_or_mod = true;
            }
        }

        if introduces_toggle_or_mod && let Some(line_no) = first_class_b_line {
            new_class_b_toggle_files.push((path, line_no));
            if !has_unship_trigger(src, &lexed) {
                violations.push(Violation {
                    rule: CLASS_B_UNSHIP_RULE,
                    path: path.to_string(),
                    line: line_no,
                    message: "Class B addition must declare a non-empty `UNSHIP_TRIGGER` constant or `Unship Trigger:` doc comment (ADR-0002 §2.3 / ADR-0023)".to_string(),
                });
            }
        }
    }

    if new_class_b_toggle_files.len() > 1 {
        for (path, line) in new_class_b_toggle_files {
            violations.push(Violation {
                rule: CLASS_AB_BOUNDARY_RULE,
                path: path.to_string(),
                line,
                message: "Class B boundary must stay isolated in a single cohesive module per addition, not scattered across multiple files (ADR-0002 §2.3)".to_string(),
            });
        }
    }
}

pub fn check_class_ab_repo_isolation(
    repo_root: &Path,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let mut scan_dirs: BTreeSet<String> = CLASS_A_CORE_PREFIXES
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let crates_dir = repo_root.join("server-rs/crates");
    if let Ok(entries) = fs::read_dir(&crates_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("af-desk-db-") {
                scan_dirs.insert(format!("server-rs/crates/{name}/src/"));
            }
        }
    }
    let mut targets = Vec::new();
    for prefix in &scan_dirs {
        let dir = repo_root.join(prefix);
        if !dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        walk_dir_skipping(&dir, repo_root, WALK_SKIP, &mut files)?;
        for (full, rel) in files {
            if rel.ends_with(".rs") && !is_test_path(&rel) {
                targets.push((full, rel));
            }
        }
    }
    let found = parallel_flat_map_try(&targets, 16, |(full, rel), local| {
        let src = match fs::read_to_string(full) {
            Ok(text) => text,
            Err(err) => return Err(format!("failed to read {rel}: {err}")),
        };
        if !src.contains("AFDESK_B_OFF")
            && !src.contains("AF_B_OFF")
            && !src.contains("CLASS_B_OFF_ENV")
            && !src.contains("class_b")
            && !CLASS_B_MODULE_IMPORTS.iter().any(|m| src.contains(m))
        {
            return Ok(());
        }
        let lexed = lex_source(Language::Rust, &src);
        for line_no in 1..=lexed.lines.len() {
            if lexed.is_line_in_test(line_no) {
                continue;
            }
            if let Some(view) = lexed.line_view(line_no)
                && line_violates_class_a_isolation(&view.code_only)
            {
                local.push(Violation {
                    rule: RepoGuardRule::ClassABBoundary.as_str(),
                    path: rel.clone(),
                    line: line_no,
                    message: "Class A core module must never reference Class B toggles or modules (ADR-0002 §2.3)".to_string(),
                });
            }
        }
        Ok(())
    })?;
    violations.extend(found);
    Ok(())
}

pub(crate) fn is_desk_db_src_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("server-rs/crates/af-desk-db") else {
        return false;
    };
    rest.starts_with("/src/")
        || rest
            .strip_prefix('-')
            .and_then(|tail| tail.split_once("/src/"))
            .is_some_and(|(suffix, _)| !suffix.is_empty() && !suffix.contains('/'))
}

fn is_class_a_core_path(path: &str) -> bool {
    (is_desk_db_src_path(path)
        || CLASS_A_CORE_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix)))
        && path.ends_with(".rs")
}

fn line_violates_class_a_isolation(code_only: &str) -> bool {
    if code_only.contains("AFDESK_B_OFF")
        || code_only.contains("AF_B_OFF")
        || code_only.contains("CLASS_B_OFF_ENV")
        || contains_ident_substring(code_only, "class_b")
    {
        return true;
    }
    let trimmed = code_only.trim_start();
    if trimmed.starts_with("use ") || trimmed.starts_with("pub use ") || trimmed.starts_with("mod ")
    {
        return CLASS_B_MODULE_IMPORTS
            .iter()
            .any(|m| contains_ident_word(trimmed, m));
    }
    false
}

fn file_name_marks_class_b(path: &str) -> bool {
    let name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    name.contains("class_b") || name.contains("class-b")
}

fn line_introduces_class_b(code_only: &str) -> bool {
    if code_only.contains("CLASS_B_OFF_ENV")
        || code_only.contains("\"AFDESK_B_OFF\"")
        || code_only.contains("\"AF_B_OFF\"")
    {
        return true;
    }
    let trimmed = code_only.trim_start();
    (trimmed.starts_with("mod ")
        || trimmed.starts_with("pub mod ")
        || trimmed.starts_with("pub(crate) mod ")
        || trimmed.starts_with("pub(super) mod ")
        || trimmed.starts_with("struct ")
        || trimmed.starts_with("pub struct ")
        || trimmed.starts_with("fn ")
        || trimmed.starts_with("pub fn "))
        && (contains_ident_substring(trimmed, "class_b") || trimmed.contains("ClassB"))
}

fn has_unship_trigger(src: &str, lexed: &LexedFile) -> bool {
    for lit in &lexed.strings {
        if lexed.is_line_in_test(lit.start_line) || lit.value.trim().is_empty() {
            continue;
        }
        if let Some(view) = lexed.line_view(lit.start_line)
            && contains_ident_word(&view.code_no_strings, "UNSHIP_TRIGGER")
        {
            return true;
        }
        let prev_line = lit.start_line.saturating_sub(1);
        if prev_line > 0
            && let Some(prev_view) = lexed.line_view(prev_line)
            && contains_ident_word(&prev_view.code_no_strings, "UNSHIP_TRIGGER")
        {
            return true;
        }
    }
    for comment in &lexed.comments {
        if lexed.is_line_in_test(comment.start_line) {
            continue;
        }
        if comment
            .content
            .to_ascii_lowercase()
            .contains("unship trigger")
        {
            return true;
        }
    }
    src.lines().enumerate().any(|(idx, line)| {
        !lexed.is_line_in_test(idx + 1) && line.contains("UNSHIP_TRIGGER") && !line.contains("\"\"")
    })
}

fn contains_ident_word(haystack: &str, word: &str) -> bool {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            return true;
        }
        i += 1;
    }
    false
}

fn contains_ident_substring(haystack: &str, sub: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if haystack[start..i].contains(sub) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}
