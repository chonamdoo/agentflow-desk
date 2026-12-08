use super::JsNumber;
use super::diff::{AddedLine, DiffFile};
use super::jsre;
use super::jstext::{basename_of, trim, trim_end, trim_start};
use super::lockfile::{MANIFEST_TO_LOCKFILES, is_disallowed_json_structure_line};
use super::patterns::{REQUIREMENTS_TXT_RE, js_re, js_rei};
use std::collections::HashSet;

pub struct Finding<'a> {
    pub line: JsNumber,
    pub reason: String,
    pub content: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Dep,
    Scripts,
    NonDep,
    Gate,
    Unknown,
}

const DEP_SECTIONS: &[&str] = &[
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "peerDependencies",
];

const NON_DEP_SECTIONS: &[&str] = &[
    "publishConfig",
    "engines",
    "exports",
    "imports",
    "funding",
    "repository",
    "bugs",
    "author",
    "workspaces",
    "keywords",
    "files",
    "bin",
];

const GATE_SECTIONS: &[&str] = &[
    "vitest",
    "jest",
    "eslintConfig",
    "biome",
    "ava",
    "mocha",
    "nyc",
    "c8",
    "overrides",
    "resolutions",
    "patchedDependencies",
    "onlyBuiltDependencies",
    "ignoredBuiltDependencies",
];

const NON_DEP_KEYS: &[&str] = &[
    "name",
    "version",
    "description",
    "license",
    "author",
    "main",
    "module",
    "types",
    "typings",
    "type",
    "private",
    "packageManager",
    "homepage",
    "repository",
    "bugs",
    "sideEffects",
    "engines",
    "os",
    "cpu",
    "bin",
    "files",
    "keywords",
    "workspaces",
    "scripts",
    "exports",
    "imports",
    "funding",
    "tag",
    "access",
    "registry",
];

const NON_SCRIPT_PRE_POST_KEYS: &[&str] = &[
    "prettier",
    "private",
    "prefix",
    "preserveSymlinks",
    "postcss",
];

const SCRIPT_SAFE_KEYS: &[&str] = &["dev", "start", "build", "lint", "format", "typecheck"];

js_re!(
    ALWAYS_UNPINNED_NPM_RE,
    r##"^(?:\*|latest|[xX](?:\.[xX])*|>=\s*0(?:\.0)*|>\s*0(?:\.0)*|)$"##
);
js_rei!(DEP_DIST_TAG_RE, r##"^(?:next|canary|alpha|beta|rc)$"##);
js_rei!(
    REMOTE_NPM_SPEC_RE,
    r##"^(?:git\+https?:|git\+ssh:|git:|git@|https?:|github:|gitlab:|bitbucket:|file:|link:|portal:|patch:)"##
);
js_re!(
    GITHUB_SHORTHAND_RE,
    r##"^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:#[^\s]+)?$"##
);
js_rei!(
    PROTECTED_SCRIPT_KEY_RE,
    r##""((?:pre|post)[^"]+|prepare|install|uninstall|(?:test|lint|typecheck|check|verify|ci)(?:[:_-][^"]*)?)"\s*:\s*"([^"]*)""##
);
js_re!(
    CARGO_DEP_TABLE_RE,
    r##"^(?:(?:workspace|target\.[^.]+)\.)?(?:dev-|build-)?dependencies(?:\.|$)|^patch\."##
);
js_re!(
    CARGO_WEAKEN_RE,
    r##"\b(?:test|harness|doctest|autotests)\s*=\s*false\b|\brequired-features\s*="##
);
js_rei!(
    PYPROJECT_GATE_TABLE_RE,
    r##"^tool\.(?:pytest|ruff|mypy|pyright|coverage|uv\.workspace)(?:\.|$)"##
);
js_rei!(
    PYPROJECT_GATE_KEY_RE,
    r##"\b(?:addopts|testpaths|norecursedirs|python_files)\s*=|^\s*\[tool\.(?:pytest|ruff|mypy|pyright|coverage|uv\.workspace)\b"##
);
js_rei!(
    PYPROJECT_INDEX_OVERRIDE_RE,
    r##"^\s*\[\[tool\.(?:uv\.index|poetry\.source)\]\]|\b(?:extra-)?index-url\s*="##
);
js_re!(SECTION_OPEN_RE, r##""([^"]+)"\s*:\s*\{"##);
js_re!(KEY_ONLY_RE, r##"^\s*"([^"]+)"\s*:\s*$"##);
js_re!(OPEN_BRACE_ONLY_RE, r##"^\s*\{\s*$"##);
js_re!(CLOSE_BRACE_RE, r##"^\s*\}\s*,?\s*$"##);
js_rei!(NPM_ALIAS_PAIR_RE, r##""([^"]+)"\s*:\s*"(npm:[^"]+)""##);
js_rei!(NPM_PREFIX_RE, r##"^npm:"##);
js_re!(KEY_VALUE_PAIR_RE, r##""([^"]+)"\s*:\s*"([^"]*)""##);
js_re!(WILDCARD_RANGE_RE, r##"(?:^|\|\||\s)\*(?:\s|\|\||$)"##);
js_re!(TOML_HEADER_RE, r##"^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}"##);
js_re!(REV_PIN_RE, r##"\brev\s*=\s*"[0-9a-fA-F]{7,40}""##);
js_re!(INLINE_REV_RE, r##"\{[^}]*\brev\s*="##);
js_re!(
    DIRECT_WILDCARD_RE,
    r##"^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*""##
);
js_re!(
    VERSION_WILDCARD_RE,
    r##"\bversion\s*=\s*"\s*(\*|latest)\s*""##
);
js_re!(CARGO_REGISTRY_RE, r##"\bregistry\s*=\s*"[^"]+""##);
js_re!(CARGO_REGISTRIES_TABLE_RE, r##"^\s*\[registries\."##);
js_re!(PATH_ASSIGN_RE, r##"\bpath\s*=\s*"[^"]+""##);
js_re!(INLINE_PATH_RE, r##"\{[^}]*\bpath\s*="##);
js_re!(GIT_ASSIGN_RE, r##"\bgit\s*=\s*"[^"]+""##);
js_re!(INLINE_GIT_RE, r##"\{[^}]*\bgit\s*="##);
js_re!(
    PYPROJECT_PATH_RE,
    r##"\b(?:path|directory)\s*=\s*["'][^"']+["']"##
);
js_rei!(
    PEP508_BAD_RE,
    r##"["']([A-Za-z0-9_.-]+(?:\[[^\]]+\])?)\s*(?:==\s*\*|>=\s*0(?:\.0)*(?:\s*$|[\s,;"'])|@\s*(?:git\+|https?:|file:)|==\s*latest\b)"##
);
js_re!(DEPENDENCIES_OPEN_RE, r##"\bdependencies\s*=\s*\["##);
js_re!(
    BARE_PKG_RE,
    r##"^\s*["']([A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?)["']\s*,?\s*$"##
);
js_rei!(
    REQ_DIRECTIVE_RE,
    r##"^(?:-e|--editable|-f|--find-links|--(?:extra-)?index-url)\b"##
);
js_rei!(
    REQ_URL_RE,
    r##"^(?:\.\.?\/|\/|[A-Za-z][A-Za-z0-9+.-]*:\/\/|git\+|file:)"##
);
js_rei!(REQ_PEP508_URL_RE, r##"@\s*(?:git\+|https?:|file:|ssh:)"##);
js_rei!(
    REQ_UNPINNED_RE,
    r##"(?:==\s*\*|>=\s*0(?:\.0)*(?:\s|$|[,;])|==\s*latest\b)"##
);
js_re!(
    REQ_BARE_RE,
    r##"^[A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?\s*$"##
);

pub fn is_tracked_manifest(path: &str) -> bool {
    let base = basename_of(path);
    MANIFEST_TO_LOCKFILES.iter().any(|(name, _)| *name == base)
        || REQUIREMENTS_TXT_RE.is_match(base)
}

fn classify_key(key: &str) -> Option<Section> {
    if GATE_SECTIONS.contains(&key) {
        Some(Section::Gate)
    } else if DEP_SECTIONS.contains(&key) {
        Some(Section::Dep)
    } else if key == "scripts" {
        Some(Section::Scripts)
    } else if NON_DEP_SECTIONS.contains(&key) {
        Some(Section::NonDep)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct JsonState {
    state: Section,
    pending: Option<Option<Section>>,
}

fn section_class(key: &str) -> Option<usize> {
    if GATE_SECTIONS.contains(&key) {
        Some(0)
    } else if DEP_SECTIONS.contains(&key) {
        Some(1)
    } else if key == "scripts" {
        Some(2)
    } else if NON_DEP_SECTIONS.contains(&key) {
        Some(3)
    } else {
        None
    }
}

fn section_opens(line: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for caps in SECTION_OPEN_RE.captures_all(line) {
        if let Some(class) = section_class(caps.get(line, 1).unwrap_or("")) {
            out.push((caps.end(), class));
        }
    }
    out
}

fn apply_json_line(st: &mut JsonState, saw: [bool; 4], line: &str) {
    const SECTIONS: [Section; 4] = [
        Section::Gate,
        Section::Dep,
        Section::Scripts,
        Section::NonDep,
    ];
    if let Some(class) = saw.iter().position(|s| *s) {
        st.state = SECTIONS[class];
        st.pending = None;
        return;
    }
    if trim_end(line).ends_with(':')
        && let Some(caps) = KEY_ONLY_RE.captures(line)
    {
        if let Some(key) = caps.get(line, 1).filter(|k| !k.is_empty()) {
            st.pending = Some(classify_key(key));
        }
    } else if st.pending.is_some() && trim(line) == "{" && OPEN_BRACE_ONLY_RE.is_match(line) {
        if let Some(Some(section)) = st.pending {
            st.state = section;
        }
        st.pending = None;
    } else if trim_start(line).starts_with('}') && CLOSE_BRACE_RE.is_match(line) {
        st.state = Section::Unknown;
        st.pending = None;
    }
}

fn json_context_state(context: &[&str]) -> JsonState {
    let mut st = JsonState {
        state: Section::Unknown,
        pending: None,
    };
    for line in context {
        let mut saw = [false; 4];
        for (_, class) in section_opens(line) {
            saw[class] = true;
        }
        apply_json_line(&mut st, saw, line);
    }
    st
}

fn infer_json_section(context: &[&str], current_line: &str) -> Section {
    let mut st = json_context_state(context);
    let mut saw = [false; 4];
    for (_, class) in section_opens(current_line) {
        saw[class] = true;
    }
    apply_json_line(&mut st, saw, current_line);
    st.state
}

pub fn is_package_json_non_dep_only_diff(file: &DiffFile) -> bool {
    if basename_of(&file.path) != "package.json" || file.added_lines.is_empty() {
        return false;
    }
    file.added_lines.iter().all(|added| {
        let section = infer_json_section(file.context(added), added.content);
        section == Section::Scripts || section == Section::NonDep
    })
}

fn is_non_script_pre_post_key(key: &str) -> bool {
    NON_SCRIPT_PRE_POST_KEYS.contains(&key.to_lowercase().as_str())
}

pub fn detect_package_json_gate_edit(file: &DiffFile, added: &AddedLine) -> Option<String> {
    if let Some(json_err) = is_disallowed_json_structure_line(added.content) {
        return Some(format!(
            "{json_err} in package.json requires explicit human override"
        ));
    }
    let section = infer_json_section(file.context(added), added.content);
    if section == Section::Gate {
        return Some(
            "Test/linter/override config section modified inside package.json requires explicit human override"
                .to_string(),
        );
    }
    for caps in PROTECTED_SCRIPT_KEY_RE.captures_all(added.content) {
        let key = caps.get(added.content, 1).unwrap_or("");
        if section == Section::Scripts
            || (section == Section::Unknown && !is_non_script_pre_post_key(key))
        {
            return Some(format!(
                "Modifying test/gate/lifecycle script '{key}' in package.json requires explicit human override"
            ));
        }
    }
    for caps in NPM_ALIAS_PAIR_RE.captures_all(added.content) {
        let key = caps.get(added.content, 1).unwrap_or("");
        let alias = caps.get(added.content, 2).unwrap_or("");
        if check_npm_alias(key, alias).is_none() {
            return Some(format!(
                "Package alias '{alias}' for '{key}' in package.json requires explicit human override"
            ));
        }
    }
    None
}

pub fn detect_removed_package_scripts(file: &DiffFile) -> Vec<String> {
    if basename_of(&file.path) != "package.json" {
        return Vec::new();
    }
    let mut removed = Vec::new();
    for line in &file.removed_lines {
        for caps in PROTECTED_SCRIPT_KEY_RE.captures_all(line) {
            let key = caps.get(line, 1).unwrap_or("");
            if !key.is_empty() && !is_non_script_pre_post_key(key) {
                removed.push(format!(
                    "Modifying or removing test/gate script '{key}' in package.json requires explicit human override"
                ));
            }
        }
    }
    removed
}

fn toml_header(text: &str) -> Option<String> {
    let caps = TOML_HEADER_RE.captures(text)?;
    let name = caps.get(text, 1).filter(|n| !n.is_empty())?;
    Some(trim(name).to_string())
}

fn resolve_toml_table(context_before: &[&str], previous: String) -> String {
    let mut table = previous;
    for ctx in context_before {
        if let Some(name) = toml_header(ctx) {
            table = name;
        }
    }
    table
}

pub fn detect_manifest_gate_weakening<'a>(file: &DiffFile<'a>) -> Vec<Finding<'a>> {
    let name = basename_of(&file.path);
    let mut out = Vec::new();
    if name == "Cargo.toml" {
        for added in &file.added_lines {
            if CARGO_WEAKEN_RE.is_match(added.content) {
                out.push(Finding {
                    line: added.line,
                    reason: "Rust test execution or required-features gate modified in Cargo.toml"
                        .to_string(),
                    content: added.content,
                });
            }
        }
    } else if name == "pyproject.toml" {
        let mut active_table = String::new();
        for added in &file.added_lines {
            active_table = resolve_toml_table(file.context(added), active_table);
            if let Some(header) = toml_header(added.content) {
                active_table = header;
            }
            if PYPROJECT_GATE_TABLE_RE.is_match(&active_table)
                || PYPROJECT_GATE_KEY_RE.is_match(added.content)
            {
                out.push(Finding {
                    line: added.line,
                    reason: "Python test/lint tool configuration modified in pyproject.toml"
                        .to_string(),
                    content: added.content,
                });
            }
        }
    }
    out
}

fn check_npm_alias(key: &str, value: &str) -> Option<String> {
    if !NPM_PREFIX_RE.is_match(value) {
        return None;
    }
    let spec = trim(&value[4..]);
    let Some(version_at) = super::jstext::index_of_after_first_char(spec, '@') else {
        return Some(format!(
            "Unpinned npm alias without version '{value}' for '{key}' in package.json"
        ));
    };
    let version = trim(&spec[version_at + 1..]);
    if ALWAYS_UNPINNED_NPM_RE.is_match(version) || DEP_DIST_TAG_RE.is_match(version) {
        return Some(format!(
            "Unpinned npm alias '{value}' for '{key}' in package.json"
        ));
    }
    None
}

fn check_package_json_line(file: &DiffFile, added: &AddedLine) -> Vec<String> {
    let mut reasons = Vec::new();
    let content: &str = added.content;
    let base = json_context_state(file.context(added));
    let opens = section_opens(content);
    let first_non_space = content.len() - trim_start(content).len();
    let mut next_open = 0;
    let mut saw = [false; 4];
    for caps in KEY_VALUE_PAIR_RE.captures_all(content) {
        let start = caps.start();
        if reasons.len() as u64 > super::MAX_VIOLATIONS {
            jsre::trip();
            break;
        }
        while next_open < opens.len() && opens[next_open].0 <= start {
            saw[opens[next_open].1] = true;
            next_open += 1;
        }
        let mut st = base;
        apply_json_line(&mut st, saw, &content[first_non_space.min(start)..start]);
        let section = st.state;
        if matches!(section, Section::Scripts | Section::NonDep | Section::Gate) {
            continue;
        }
        let key = caps.get(content, 1).unwrap_or("");
        let value = trim(caps.get(content, 2).unwrap_or(""));
        if NON_DEP_KEYS.contains(&key) && section != Section::Dep {
            continue;
        }
        if value.starts_with("workspace:") {
            continue;
        }
        if ALWAYS_UNPINNED_NPM_RE.is_match(value) {
            reasons.push(format!(
                "Unpinned dependency range '{value}' for '{key}' in package.json"
            ));
            continue;
        }
        if DEP_DIST_TAG_RE.is_match(value)
            && (section == Section::Dep || !SCRIPT_SAFE_KEYS.contains(&key))
        {
            reasons.push(format!(
                "Unpinned dist-tag '{value}' for '{key}' in package.json"
            ));
            continue;
        }
        if let Some(alias_err) = check_npm_alias(key, value) {
            reasons.push(alias_err);
            continue;
        }
        if REMOTE_NPM_SPEC_RE.is_match(value) || GITHUB_SHORTHAND_RE.is_match(value) {
            reasons.push(format!(
                "Unpinned or local/remote dependency source '{value}' for '{key}' in package.json"
            ));
            continue;
        }
        if WILDCARD_RANGE_RE.is_match(value) {
            reasons.push(format!(
                "Wildcard dependency range '{value}' for '{key}' in package.json"
            ));
        }
    }
    reasons
}

fn finding<'a>(added: &AddedLine<'a>, reason: String) -> Finding<'a> {
    jsre::count_item(super::MAX_VIOLATIONS);
    Finding {
        line: added.line,
        reason,
        content: added.content,
    }
}

fn check_cargo_toml_file<'a>(file: &DiffFile<'a>) -> Vec<Finding<'a>> {
    let mut out = Vec::new();
    let mut table_rev_set: HashSet<String> = HashSet::new();
    let mut line_tables: Vec<String> = Vec::with_capacity(file.added_lines.len());
    let mut active_table = String::new();

    for added in &file.added_lines {
        if jsre::budget_exhausted() {
            break;
        }
        active_table = resolve_toml_table(file.context(added), active_table);
        if let Some(header) = toml_header(added.content) {
            active_table = header;
        }
        line_tables.push(active_table.clone());
        if REV_PIN_RE.is_match(added.content) && !INLINE_REV_RE.is_match(added.content) {
            table_rev_set.insert(active_table.clone());
        }
        let mut ctx_table = String::new();
        for ctx in file.context(added) {
            if let Some(header) = toml_header(ctx) {
                ctx_table = header;
            } else if !ctx_table.is_empty() && REV_PIN_RE.is_match(ctx) {
                table_rev_set.insert(ctx_table.clone());
            }
        }
    }

    for (added, table) in file.added_lines.iter().zip(line_tables.iter()) {
        let content: &str = added.content;
        if let Some(caps) = DIRECT_WILDCARD_RE.captures(content) {
            out.push(finding(
                added,
                format!(
                    "Unpinned Cargo dependency range '{}' for '{}'",
                    caps.get(content, 2).unwrap_or(""),
                    caps.get(content, 1).unwrap_or("")
                ),
            ));
            continue;
        }
        if let Some(caps) = VERSION_WILDCARD_RE.captures(content) {
            out.push(finding(
                added,
                format!(
                    "Unpinned Cargo dependency range '{}'",
                    caps.get(content, 1).unwrap_or("")
                ),
            ));
        }
        if CARGO_REGISTRY_RE.is_match(content) || CARGO_REGISTRIES_TABLE_RE.is_match(content) {
            out.push(finding(
                added,
                "Custom Cargo registry override is blocked".to_string(),
            ));
        }
        let is_dep_path = PATH_ASSIGN_RE.is_match(content)
            && (INLINE_PATH_RE.is_match(content) || CARGO_DEP_TABLE_RE.is_match(table));
        if is_dep_path {
            out.push(finding(
                added,
                "Unpinned Cargo local path dependency is blocked".to_string(),
            ));
        }
        if GIT_ASSIGN_RE.is_match(content) {
            let same_line_rev = REV_PIN_RE.is_match(content);
            let inline_table = INLINE_GIT_RE.is_match(content);
            let pinned_in_same_table = !table.is_empty() && table_rev_set.contains(table);
            let unpinned = if inline_table {
                !same_line_rev
            } else {
                !same_line_rev && !pinned_in_same_table
            };
            if unpinned {
                out.push(finding(
                    added,
                    "Cargo git dependency without a pinned commit rev".to_string(),
                ));
            }
        }
    }
    out
}

fn check_pyproject_toml_line(file: &DiffFile, added: &AddedLine) -> Vec<String> {
    let mut reasons = Vec::new();
    let content: &str = added.content;
    if PYPROJECT_INDEX_OVERRIDE_RE.is_match(content) {
        reasons
            .push("Custom Python package index override in pyproject.toml is blocked".to_string());
    }
    if PYPROJECT_PATH_RE.is_match(content) {
        reasons.push(
            "Local path/directory Python dependency in pyproject.toml is blocked".to_string(),
        );
    }
    if let Some(caps) = DIRECT_WILDCARD_RE.captures(content) {
        reasons.push(format!(
            "Unpinned Python dependency range '{}' for '{}'",
            caps.get(content, 2).unwrap_or(""),
            caps.get(content, 1).unwrap_or("")
        ));
        return reasons;
    }
    if let Some(caps) = VERSION_WILDCARD_RE.captures(content) {
        reasons.push(format!(
            "Unpinned Python dependency range '{}'",
            caps.get(content, 1).unwrap_or("")
        ));
    }
    if let Some(caps) = PEP508_BAD_RE.captures(content) {
        reasons.push(format!(
            "Unpinned or remote Python dependency specifier for '{}'",
            caps.get(content, 1).unwrap_or("")
        ));
        return reasons;
    }
    if file
        .context(added)
        .iter()
        .any(|line| DEPENDENCIES_OPEN_RE.is_match(line))
        && let Some(caps) = BARE_PKG_RE.captures(content)
        && let Some(name) = caps.get(content, 1).filter(|n| !n.is_empty())
    {
        reasons.push(format!(
            "Unpinned Python dependency '{name}' without version constraint"
        ));
    }
    reasons
}

fn check_requirements_txt_line(added: &AddedLine) -> Vec<String> {
    let trimmed = trim(added.content);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Vec::new();
    }
    if REQ_DIRECTIVE_RE.is_match(trimmed) {
        return vec![format!(
            "Editable, local, or custom-index directive in requirements file: '{trimmed}'"
        )];
    }
    if REQ_URL_RE.is_match(trimmed) {
        return vec![format!(
            "Unpinned local or remote URL dependency in requirements file: '{trimmed}'"
        )];
    }
    if REQ_PEP508_URL_RE.is_match(trimmed) {
        return vec![format!(
            "Remote or local PEP 508 URL dependency in requirements file: '{trimmed}'"
        )];
    }
    if REQ_UNPINNED_RE.is_match(trimmed) {
        return vec![format!(
            "Unpinned version range in requirements file: '{trimmed}'"
        )];
    }
    if REQ_BARE_RE.is_match(trimmed) {
        return vec![format!(
            "Unpinned Python dependency '{trimmed}' without version constraint"
        )];
    }
    Vec::new()
}

pub fn inspect_manifest_file<'a>(file: &DiffFile<'a>) -> Vec<Finding<'a>> {
    let name = basename_of(&file.path);
    if name == "Cargo.toml" {
        return check_cargo_toml_file(file);
    }
    let mut out = Vec::new();
    for added in &file.added_lines {
        if jsre::budget_exhausted() {
            break;
        }
        let reasons = if name == "package.json" {
            check_package_json_line(file, added)
        } else if name == "pyproject.toml" {
            check_pyproject_toml_line(file, added)
        } else if REQUIREMENTS_TXT_RE.is_match(name) {
            check_requirements_txt_line(added)
        } else {
            Vec::new()
        };
        for reason in reasons {
            out.push(finding(added, reason));
        }
    }
    out
}
