use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use crate::feature_map::{
    DynamicTestid, ScopedTempDir, collect_web_testids, is_ident_byte, is_selector_byte,
    parse_dynamic_testid_expr, read_text_lossy, skip_ascii_ws, verify_feature_map,
    walk_files_with_extension, web_dynamic_testids_in_text, web_testids_in_text,
};

pub const WEB_CONTROLS_BASELINE: &str = "tools/feature-map-unmapped-web-controls-pending.txt";
pub const CANONICAL_FEATURE_MAP: &str = "docs/qa/desk-feature-map.md";
pub const WEB_SOURCE_ROOT: &str = "app/apps/web/src";

pub const ACTION_INTRINSIC_TAGS: [&str; 8] = [
    "a", "button", "form", "input", "option", "select", "summary", "textarea",
];

pub const ACTION_COMPONENT_TAGS: [&str; 30] = [
    "AlertDialogAction",
    "AlertDialogCancel",
    "AlertDialogTrigger",
    "Button",
    "CommandInput",
    "CommandItem",
    "ContextMenuCheckboxItem",
    "ContextMenuItem",
    "ContextMenuRadioItem",
    "ContextMenuSubTrigger",
    "ContextMenuTrigger",
    "DialogClose",
    "DialogTrigger",
    "DropdownMenuCheckboxItem",
    "DropdownMenuItem",
    "DropdownMenuRadioItem",
    "DropdownMenuSubTrigger",
    "DropdownMenuTrigger",
    "FilterChip",
    "Input",
    "InputGroupInput",
    "InputGroupTextarea",
    "Link",
    "PopoverTrigger",
    "SelectItem",
    "SelectTrigger",
    "SheetClose",
    "SheetTrigger",
    "Switch",
    "Textarea",
];

pub const ACTION_COMPONENT_SUFFIX: &str = "Button";

pub const ACTION_HANDLER_ATTRS: [&str; 12] = [
    "onChange",
    "onCheckedChange",
    "onClick",
    "onDoubleClick",
    "onInput",
    "onKeyDown",
    "onMouseDown",
    "onPointerDown",
    "onSelect",
    "onSubmit",
    "onToggle",
    "onValueChange",
];

pub const ACTION_ROLES: [&str; 15] = [
    "button",
    "checkbox",
    "combobox",
    "link",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "searchbox",
    "slider",
    "spinbutton",
    "switch",
    "tab",
    "textbox",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsxAttr {
    pub name: String,
    pub literal: Option<String>,
    pub expr: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsxOpeningTag {
    pub name: String,
    pub attrs: Vec<JsxAttr>,
}

impl JsxOpeningTag {
    fn literal(&self, attr: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.name == attr)
            .and_then(|a| a.literal.as_deref())
    }

    pub fn testid(&self) -> Option<&str> {
        self.literal("data-testid")
            .filter(|v| !v.is_empty() && v.bytes().all(is_selector_byte))
    }

    pub fn testids(&self) -> Vec<String> {
        let Some(attr) = self.attrs.iter().find(|a| a.name == "data-testid") else {
            return Vec::new();
        };
        if let Some(lit) = attr
            .literal
            .as_deref()
            .filter(|v| !v.is_empty() && v.bytes().all(is_selector_byte))
        {
            return vec![lit.to_string()];
        }
        if let Some(expr) = attr.expr.as_deref()
            && let DynamicTestid::Conditional { ids, .. } = parse_dynamic_testid_expr(expr)
        {
            return ids;
        }
        Vec::new()
    }

    pub fn component_test_id_prop(&self) -> Option<&str> {
        let leaf = self.name.rsplit('.').next().unwrap_or(&self.name);
        if !leaf.starts_with(|c: char| c.is_ascii_uppercase()) {
            return None;
        }
        self.literal("testId")
            .filter(|v| !v.is_empty() && v.bytes().all(is_selector_byte))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ActionRule {
    IntrinsicTag,
    ComponentTag,
    ComponentSuffix,
    Handler,
    Role,
    Unlocated,
}

pub fn classify_tag(tag: &JsxOpeningTag) -> Option<ActionRule> {
    let leaf = tag.name.rsplit('.').next().unwrap_or(&tag.name);
    let is_component = leaf.bytes().next().is_some_and(|b| b.is_ascii_uppercase());
    if !is_component && ACTION_INTRINSIC_TAGS.contains(&leaf) {
        return Some(ActionRule::IntrinsicTag);
    }
    if is_component && ACTION_COMPONENT_TAGS.contains(&leaf) {
        return Some(ActionRule::ComponentTag);
    }
    if is_component && leaf.ends_with(ACTION_COMPONENT_SUFFIX) {
        return Some(ActionRule::ComponentSuffix);
    }
    if tag
        .attrs
        .iter()
        .any(|a| ACTION_HANDLER_ATTRS.contains(&a.name.as_str()))
    {
        return Some(ActionRule::Handler);
    }
    if tag
        .literal("role")
        .is_some_and(|role| ACTION_ROLES.contains(&role))
    {
        return Some(ActionRule::Role);
    }
    None
}

fn is_attr_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':')
}

pub(crate) fn skip_quoted(bytes: &[u8], open: usize) -> usize {
    let quote = bytes[open];
    let mut cur = open + 1;
    while cur < bytes.len() {
        match bytes[cur] {
            b'\\' => cur += 2,
            b'\n' => return cur,
            b if b == quote => return cur + 1,
            _ => cur += 1,
        }
    }
    bytes.len()
}

pub(crate) fn skip_template(bytes: &[u8], open: usize) -> Option<usize> {
    let mut cur = open + 1;
    while cur < bytes.len() {
        match bytes[cur] {
            b'\\' => cur += 2,
            b'`' => return Some(cur + 1),
            b'$' if bytes.get(cur + 1) == Some(&b'{') => cur = skip_braced(bytes, cur + 1)?,
            _ => cur += 1,
        }
    }
    None
}

fn skip_comment(bytes: &[u8], start: usize) -> usize {
    let mut cur = start + 2;
    if bytes[start + 1] == b'/' {
        while cur < bytes.len() && bytes[cur] != b'\n' {
            cur += 1;
        }
        return cur;
    }
    while cur + 1 < bytes.len() && !(bytes[cur] == b'*' && bytes[cur + 1] == b'/') {
        cur += 1;
    }
    (cur + 2).min(bytes.len())
}

pub(crate) fn skip_braced(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut cur = open;
    while cur < bytes.len() {
        match bytes[cur] {
            b'{' => {
                depth += 1;
                cur += 1;
            }
            b'}' => {
                depth = depth.checked_sub(1)?;
                cur += 1;
                if depth == 0 {
                    return Some(cur);
                }
            }
            b'"' | b'\'' => cur = skip_quoted(bytes, cur),
            b'`' => cur = skip_template(bytes, cur)?,
            b'/' if matches!(bytes.get(cur + 1), Some(b'/' | b'*')) => {
                cur = skip_comment(bytes, cur);
            }
            _ => cur += 1,
        }
    }
    None
}

fn skip_type_args(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut cur = open;
    while cur < bytes.len() {
        match bytes[cur] {
            b'<' => {
                depth += 1;
                cur += 1;
            }
            b'>' => {
                depth = depth.checked_sub(1)?;
                cur += 1;
                if depth == 0 {
                    return Some(cur);
                }
            }
            b'=' if bytes.get(cur + 1) == Some(&b'>') => cur += 2,
            b'"' | b'\'' => cur = skip_quoted(bytes, cur),
            b'`' => cur = skip_template(bytes, cur)?,
            b'{' => cur = skip_braced(bytes, cur)?,
            _ => cur += 1,
        }
    }
    None
}

fn parse_opening_tag(text: &str, name_start: usize) -> Option<JsxOpeningTag> {
    let bytes = text.as_bytes();
    let mut cur = name_start;
    while cur < bytes.len() && (is_ident_byte(bytes[cur]) || bytes[cur] == b'.') {
        cur += 1;
    }
    let name = text[name_start..cur].to_string();
    let leaf = name.rsplit('.').next().unwrap_or(&name);
    if leaf.starts_with(|c: char| c.is_ascii_uppercase()) && bytes.get(cur) == Some(&b'<') {
        cur = skip_type_args(bytes, cur)?;
    }
    let mut attrs = Vec::new();
    loop {
        cur = skip_ascii_ws(bytes, cur);
        match *bytes.get(cur)? {
            b'>' => break,
            b'/' if bytes.get(cur + 1) == Some(&b'>') => break,
            b'/' if matches!(bytes.get(cur + 1), Some(b'/' | b'*')) => {
                cur = skip_comment(bytes, cur);
            }
            b'{' => cur = skip_braced(bytes, cur)?,
            b if is_attr_name_byte(b) => {
                let attr_start = cur;
                while cur < bytes.len() && is_attr_name_byte(bytes[cur]) {
                    cur += 1;
                }
                let attr_name = text[attr_start..cur].to_string();
                let after_name = skip_ascii_ws(bytes, cur);
                let mut literal = None;
                let mut expr = None;
                if bytes.get(after_name) == Some(&b'=') {
                    cur = skip_ascii_ws(bytes, after_name + 1);
                    match *bytes.get(cur)? {
                        b'"' | b'\'' => {
                            let end = skip_quoted(bytes, cur);
                            if end <= cur + 1 || bytes.get(end - 1) != Some(&bytes[cur]) {
                                return None;
                            }
                            literal = Some(text[cur + 1..end - 1].to_string());
                            cur = end;
                        }
                        b'{' => {
                            let end = skip_braced(bytes, cur)?;
                            expr = Some(text[cur + 1..end - 1].to_string());
                            cur = end;
                        }
                        _ => return None,
                    }
                }
                attrs.push(JsxAttr {
                    name: attr_name,
                    literal,
                    expr,
                });
            }
            _ => return None,
        }
    }
    Some(JsxOpeningTag { name, attrs })
}

pub fn scan_jsx_opening_tags(text: &str) -> Vec<JsxOpeningTag> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    for pos in 0..bytes.len() {
        if bytes[pos] != b'<'
            || (pos > 0 && is_ident_byte(bytes[pos - 1]))
            || !bytes.get(pos + 1).is_some_and(u8::is_ascii_alphabetic)
        {
            continue;
        }
        if let Some(tag) = parse_opening_tag(text, pos + 1) {
            out.push(tag);
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebTestidClassification {
    pub all: BTreeSet<String>,
    pub action: BTreeMap<String, ActionRule>,
    pub unparsed_dynamic_testids: usize,
}

pub fn classify_web_testids(repo_root: &Path) -> WebTestidClassification {
    let all = collect_web_testids(repo_root);
    let mut located: BTreeMap<String, Option<ActionRule>> = BTreeMap::new();
    let mut partially_parsed: BTreeSet<String> = BTreeSet::new();
    let mut unparsed_dynamic_testids = 0usize;
    for path in walk_files_with_extension(&repo_root.join(WEB_SOURCE_ROOT), "tsx") {
        let text = read_text_lossy(&path);
        let (conditional, _templates, unparsed) = web_dynamic_testids_in_text(&text);
        unparsed_dynamic_testids += unparsed;
        let mut raw_counts: BTreeMap<String, usize> = BTreeMap::new();
        for testid in web_testids_in_text(&text).into_iter().chain(conditional) {
            *raw_counts.entry(testid).or_insert(0) += 1;
        }
        let mut parsed_counts: BTreeMap<String, usize> = BTreeMap::new();
        for tag in scan_jsx_opening_tags(&text) {
            let rule = classify_tag(&tag);
            for testid in tag.testids() {
                if !all.contains(&testid) {
                    continue;
                }
                *parsed_counts.entry(testid.clone()).or_insert(0) += 1;
                let slot = located.entry(testid).or_insert(None);
                *slot = match (*slot, rule) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
        }
        for (testid, raw) in raw_counts {
            if parsed_counts.get(&testid).copied().unwrap_or(0) < raw {
                partially_parsed.insert(testid);
            }
        }
    }
    let mut action = BTreeMap::new();
    for testid in &all {
        match located.get(testid) {
            Some(Some(rule)) => {
                action.insert(testid.clone(), *rule);
            }
            Some(None) if !partially_parsed.contains(testid) => {}
            _ => {
                action.insert(testid.clone(), ActionRule::Unlocated);
            }
        }
    }
    WebTestidClassification {
        all,
        action,
        unparsed_dynamic_testids,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebControlsReport {
    pub ok: bool,
    pub baseline: String,
    pub total_testids: usize,
    pub user_action_testids: usize,
    pub display_testids: usize,
    pub unparsed_dynamic_testids: usize,
    pub user_action_by_rule: BTreeMap<ActionRule, usize>,
    pub unlocated_testids: Vec<String>,
    pub mapped_user_action_testids: usize,
    pub unmapped_user_action_testids: usize,
    pub baseline_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_baseline_count: Option<usize>,
    pub new_unmapped: Vec<String>,
    pub stale_baseline: Vec<String>,
    pub grown_baseline: Vec<String>,
    pub errors: Vec<String>,
}

pub fn is_canonical_feature_map(repo_root: &Path, feature_map_path: &Path) -> bool {
    let canonical = repo_root.join(CANONICAL_FEATURE_MAP);
    match (
        fs::canonicalize(&canonical),
        fs::canonicalize(feature_map_path),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => canonical == feature_map_path,
    }
}

fn is_baseline_entry(entry: &str) -> bool {
    !entry.is_empty()
        && !entry.starts_with('*')
        && entry.bytes().all(|b| is_selector_byte(b) || b == b'*')
}

pub fn parse_baseline(raw: &str, label: &str, errors: &mut Vec<String>) -> BTreeSet<String> {
    let mut entries = BTreeSet::new();
    let mut prev: Option<String> = None;
    for (idx, line) in raw.lines().enumerate() {
        let entry = line.trim();
        if entry.is_empty() {
            continue;
        }
        let line_no = idx + 1;
        if !is_baseline_entry(entry) {
            errors.push(format!("{label}:{line_no}: invalid testid `{entry}`"));
            continue;
        }
        if !entries.insert(entry.to_string()) {
            errors.push(format!("{label}:{line_no}: duplicate testid `{entry}`"));
            continue;
        }
        if prev.as_deref().is_some_and(|p| p > entry) {
            errors.push(format!(
                "{label}:{line_no}: entries must be sorted (`{entry}` follows `{}`)",
                prev.as_deref().unwrap_or_default()
            ));
        }
        prev = Some(entry.to_string());
    }
    entries
}

fn git_stdout(repo_root: &Path, args: &[&str], errors: &mut Vec<String>) -> Option<String> {
    match Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
    {
        Ok(out) if out.status.success() => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => {
            errors.push(format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
            None
        }
        Err(err) => {
            errors.push(format!("git {} failed: {err}", args.join(" ")));
            None
        }
    }
}

pub fn read_base_baseline(
    repo_root: &Path,
    base_ref: &str,
    errors: &mut Vec<String>,
) -> Option<BTreeSet<String>> {
    if base_ref.is_empty() || base_ref.starts_with('-') {
        errors.push(format!("invalid git base ref `{base_ref}`"));
        return None;
    }
    let rev = format!("{base_ref}^{{commit}}");
    let sha = git_stdout(
        repo_root,
        &["rev-parse", "--verify", "--end-of-options", &rev],
        errors,
    )?
    .trim()
    .to_string();
    let listed = git_stdout(
        repo_root,
        &["ls-tree", "--name-only", &sha, "--", WEB_CONTROLS_BASELINE],
        errors,
    )?;
    if listed.trim().is_empty() {
        return None;
    }
    let spec = format!("{sha}:{WEB_CONTROLS_BASELINE}");
    let raw = git_stdout(repo_root, &["show", &spec], errors)?;
    Some(parse_baseline(&raw, &spec, errors))
}

pub fn audit_web_controls(
    repo_root: &Path,
    mapped_testids: &BTreeSet<String>,
    base_ref: Option<&str>,
) -> WebControlsReport {
    let classification = classify_web_testids(repo_root);
    let mut errors = Vec::new();
    let baseline_path = repo_root.join(WEB_CONTROLS_BASELINE);
    let baseline = if baseline_path.is_file() {
        match fs::read_to_string(&baseline_path) {
            Ok(raw) => parse_baseline(&raw, WEB_CONTROLS_BASELINE, &mut errors),
            Err(err) => {
                errors.push(format!("failed to read {WEB_CONTROLS_BASELINE}: {err}"));
                BTreeSet::new()
            }
        }
    } else {
        BTreeSet::new()
    };

    let mut by_rule: BTreeMap<ActionRule, usize> = BTreeMap::new();
    for rule in classification.action.values() {
        *by_rule.entry(*rule).or_insert(0) += 1;
    }
    let unmapped: BTreeSet<String> = classification
        .action
        .keys()
        .filter(|id| !mapped_testids.contains(*id))
        .cloned()
        .collect();
    let new_unmapped: Vec<String> = unmapped.difference(&baseline).cloned().collect();
    let stale_baseline: Vec<String> = baseline.difference(&unmapped).cloned().collect();

    let base_baseline = base_ref.and_then(|base| read_base_baseline(repo_root, base, &mut errors));
    let grown_baseline: Vec<String> = base_baseline
        .as_ref()
        .map(|base| baseline.difference(base).cloned().collect())
        .unwrap_or_default();

    let user_action = classification.action.len();
    WebControlsReport {
        ok: errors.is_empty()
            && new_unmapped.is_empty()
            && stale_baseline.is_empty()
            && grown_baseline.is_empty(),
        baseline: WEB_CONTROLS_BASELINE.to_string(),
        total_testids: classification.all.len(),
        user_action_testids: user_action,
        display_testids: classification.all.len() - user_action,
        unparsed_dynamic_testids: classification.unparsed_dynamic_testids,
        user_action_by_rule: by_rule,
        unlocated_testids: classification
            .action
            .iter()
            .filter(|(_, rule)| **rule == ActionRule::Unlocated)
            .map(|(id, _)| id.clone())
            .collect(),
        mapped_user_action_testids: user_action - unmapped.len(),
        unmapped_user_action_testids: unmapped.len(),
        baseline_count: baseline.len(),
        base_baseline_count: base_baseline.as_ref().map(BTreeSet::len),
        new_unmapped,
        stale_baseline,
        grown_baseline,
        errors,
    }
}

struct WebControlProbe {
    name: &'static str,
    extra_source: &'static str,
    extra_map: &'static str,
    baseline: &'static str,
    expect_ok: bool,
    expect_new: &'static [&'static str],
    expect_stale: &'static [&'static str],
}

const WEB_CONTROL_FIXTURE_SOURCE: &str = r#"export function Probe() {
  return (
    <section data-testid="probe-panel">
      <button data-testid="probe-mapped-action" onClick={() => go("}")}>Go</button>
      <button type="button" data-testid="probe-legacy-action">Old</button>
      <span data-testid="probe-label">x</span>
    </section>
  );
}
"#;

const WEB_CONTROL_FIXTURE_MAP: &str =
    "`testid:probe-mapped-action` `gpui-id:probe-gpui` `ios-id:probe-ios` `api:/api/probe`\n";

const WEB_CONTROL_PROBES: [WebControlProbe; 10] = [
    WebControlProbe {
        name: "clean-fixture",
        extra_source: "",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: true,
        expect_new: &[],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "new-unmapped-action",
        extra_source: "export const N = () => <Button data-testid=\"probe-new-action\" />;\n",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: false,
        expect_new: &["probe-new-action"],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "new-action-mapped",
        extra_source: "export const N = () => <Button data-testid=\"probe-new-action\" />;\n",
        extra_map: "`testid:probe-new-action`\n",
        baseline: "probe-legacy-action\n",
        expect_ok: true,
        expect_new: &[],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "baseline-ghost-entry",
        extra_source: "",
        extra_map: "",
        baseline: "probe-legacy-action\nprobe-zz-ghost\n",
        expect_ok: false,
        expect_new: &[],
        expect_stale: &["probe-zz-ghost"],
    },
    WebControlProbe {
        name: "mapped-without-shrink",
        extra_source: "",
        extra_map: "`testid:probe-legacy-action`\n",
        baseline: "probe-legacy-action\n",
        expect_ok: false,
        expect_new: &[],
        expect_stale: &["probe-legacy-action"],
    },
    WebControlProbe {
        name: "display-unmapped",
        extra_source: "export const D = () => <div className=\"x\" data-testid=\"probe-new-display\" />;\n",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: true,
        expect_new: &[],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "role-button",
        extra_source: "export const R = () => <div role=\"button\" data-testid=\"probe-role\" />;\n",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: false,
        expect_new: &["probe-role"],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "handler-on-container",
        extra_source: "export const H = () => <li onKeyDown={(e) => e.key === \"}\" && f()} data-testid=\"probe-handler\" />;\n",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: false,
        expect_new: &["probe-handler"],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "partially-parsed-occurrences",
        extra_source: "export const P = () => <div data-testid=\"probe-partial\" />;\nexport const Q = () => <button data-testid=\"probe-partial\" onClick={go} #x />;\n",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: false,
        expect_new: &["probe-partial"],
        expect_stale: &[],
    },
    WebControlProbe {
        name: "conditional-unmapped-action",
        extra_source: "export const C = ({ flag }: { flag: boolean }) => <Button data-testid={flag ? \"probe-cond-a\" : \"probe-cond-b\"} />;\n",
        extra_map: "",
        baseline: "probe-legacy-action\n",
        expect_ok: false,
        expect_new: &["probe-cond-a", "probe-cond-b"],
        expect_stale: &[],
    },
];

fn write_fixture(root: &Path, rel: &str, body: &str) -> Result<(), String> {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    fs::write(&path, body).map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn write_web_control_fixture(
    root: &Path,
    extra_source: &str,
    extra_map: &str,
    baseline: &str,
) -> Result<(), String> {
    write_fixture(
        root,
        "app/apps/web/src/Probe.tsx",
        &format!("{WEB_CONTROL_FIXTURE_SOURCE}{extra_source}"),
    )?;
    write_fixture(
        root,
        "experiments/desk-gpui/crates/desk-gpui/src/probe.rs",
        "fn v() { div().id(\"probe-gpui\"); }\n",
    )?;
    write_fixture(
        root,
        "mobile/ios/Probe.swift",
        "v.accessibilityIdentifier(\"probe-ios\")\n",
    )?;
    write_fixture(
        root,
        "server-rs/crates/af-desk-server/src/routes_wave0.rs",
        "fn r(path: &str) { if path == \"/api/probe\" {} }\n",
    )?;
    write_fixture(
        root,
        CANONICAL_FEATURE_MAP,
        &format!("{WEB_CONTROL_FIXTURE_MAP}{extra_map}"),
    )?;
    write_fixture(root, WEB_CONTROLS_BASELINE, baseline)
}

pub fn run_web_control_self_test_probes() -> Result<usize, String> {
    for probe in &WEB_CONTROL_PROBES {
        let tmp = ScopedTempDir::new("af-feature-map-webctl-")
            .map_err(|e| format!("unable to create temp dir: {e}"))?;
        write_web_control_fixture(
            &tmp.path,
            probe.extra_source,
            probe.extra_map,
            probe.baseline,
        )?;
        let report = verify_feature_map(&tmp.path, &tmp.path.join(CANONICAL_FEATURE_MAP));
        let Some(web) = report.web_controls.as_ref() else {
            return Err(format!(
                "web-control probe '{}' did not run the reverse check",
                probe.name
            ));
        };
        if !report.missing.is_empty() || report.error.is_some() {
            return Err(format!(
                "web-control probe '{}' failed the forward selector check: {report:?}",
                probe.name
            ));
        }
        if report.ok != probe.expect_ok
            || web.new_unmapped != probe.expect_new
            || web.stale_baseline != probe.expect_stale
        {
            return Err(format!(
                "web-control probe '{}' expected ok={} new={:?} stale={:?}, got ok={} new={:?} stale={:?}",
                probe.name,
                probe.expect_ok,
                probe.expect_new,
                probe.expect_stale,
                report.ok,
                web.new_unmapped,
                web.stale_baseline
            ));
        }
    }
    Ok(WEB_CONTROL_PROBES.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag_of(src: &str) -> JsxOpeningTag {
        scan_jsx_opening_tags(src)
            .into_iter()
            .find(|t| t.testid().is_some())
            .expect("tag with testid")
    }

    #[test]
    fn classifies_action_and_display_tags() {
        let cases = [
            (
                r#"<button data-testid="a" />"#,
                Some(ActionRule::IntrinsicTag),
            ),
            (
                r#"<Button variant="ghost" data-testid="a" />"#,
                Some(ActionRule::ComponentTag),
            ),
            (r#"<DialogPrimitive.Content data-testid="a" />"#, None),
            (
                r#"<ExportAllButton data-testid="a" />"#,
                Some(ActionRule::ComponentSuffix),
            ),
            (
                r#"<div onClick={() => run(">")} data-testid="a">"#,
                Some(ActionRule::Handler),
            ),
            (
                r#"<div role="switch" data-testid="a">"#,
                Some(ActionRule::Role),
            ),
            (r#"<div role="status" data-testid="a">"#, None),
            (
                "<Panel\n  data-testid=\"a\"\n  // can't\n  onClick={go}\n>",
                Some(ActionRule::Handler),
            ),
            (r#"<section {...props} data-testid="a">"#, None),
            (r#"<Badge tone={`x-${y}`} data-testid="a">"#, None),
        ];
        for (src, expected) in cases {
            assert_eq!(classify_tag(&tag_of(src)), expected, "{src}");
        }
    }

    #[test]
    fn ignores_generics_and_comparisons() {
        let tags = scan_jsx_opening_tags("const a = useState<string>(x); if (i <n) {}");
        assert!(tags.iter().all(|t| t.name != "string"));
    }

    #[test]
    fn baseline_rejects_unsorted_duplicate_and_invalid() {
        let mut errors = Vec::new();
        let parsed = parse_baseline("b\na\na\nbad id\n*-bad\nfoo-*\n", "x", &mut errors);
        assert_eq!(parsed.len(), 3);
        assert!(parsed.contains("foo-*"));
        assert_eq!(errors.len(), 4, "{errors:?}");
    }

    #[test]
    fn self_test_probes_pass() {
        assert_eq!(
            run_web_control_self_test_probes(),
            Ok(WEB_CONTROL_PROBES.len())
        );
    }
}
