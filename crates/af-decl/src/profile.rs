//! Profile YAML (design §7.1·§9, v1 profile schema + stage-1 keys) and its
//! `.local.yaml` overrides (R15 D-P3).
//!
//! Closed at every level (#300·G-P15). Gate mappings take exactly the eight
//! keys `id, command, required, phase, timeout_s, execution, ci_check` (#325)
//! and the 1b `network ∈ {none, required}` (§9 G-P8, §32.x
//! feat/1b-network-gates — omitted means `none` and is not spelled out, so
//! existing profiles keep their normal form and digests);
//! `phase ∈ {pre-commit, pre-push, post-merge}`, absent or blank =
//! `pre-commit` (#130·#132). `bundle.pinned.profile.digest` is the digest of
//! the profile file's raw bytes (#300). Overrides are merged in the order
//! profile → `<id>.local.yaml` → `<id>@<stack>.local.yaml`: mappings merge
//! key by key, lists and scalars are replaced, and the canonical digest of
//! the merged profile is `local_override_digest`.

use af_core::lint::{DIFF_CHECK_RULES, KINDS, LIMIT_MAX, SIZE_LIMIT_KEYS};
use af_core::secret::{SECRET_MARKER, secret_shaped};
use serde_json::Value as J;

use crate::canonical_digest;
use crate::error::DeclError;
use crate::schema::{
    Cx, R, boolean, index, int_range, mapping, obj, one_of, positive, rel_glob, seq, text,
    text_list, uint,
};
use crate::sha256_hex;
use crate::yaml::{self, Node, Value};

pub const PHASES: &[&str] = &["pre-commit", "pre-push", "post-merge"];
pub const DEFAULT_PHASE: &str = "pre-commit";
pub const GATE_KEYS: &[&str] = &[
    "id",
    "command",
    "required",
    "phase",
    "timeout_s",
    "execution",
    "ci_check",
    "network",
    "mode",
];

pub const GATE_MODES: &[&str] = &["enforce", "observe"];
pub const DEFAULT_GATE_MODE: &str = "enforce";

pub fn gate_is_required(gate: &J, observe_enabled: bool) -> bool {
    (!observe_enabled || gate.get("mode").and_then(J::as_str) != Some("observe"))
        && gate["required"].as_bool().unwrap_or(true)
}

pub fn required_gate_count(profile: &J) -> usize {
    profile["gates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|gate| gate_is_required(gate, true))
        .count()
}

pub fn gate_display_id(id: &str, observe: bool) -> &str {
    if observe && secret_shaped(id).is_some() {
        SECRET_MARKER
    } else {
        id
    }
}

pub fn uses_gate_mode(profile: &J) -> bool {
    let has_mode = |gates: Option<&J>| {
        gates
            .and_then(J::as_array)
            .is_some_and(|list| list.iter().any(|g| g.get("mode").is_some()))
    };
    if has_mode(profile.get("gates")) || lint_uses_mode(profile) {
        return true;
    }
    profile
        .get("gate_variants")
        .and_then(J::as_array)
        .is_some_and(|variants| variants.iter().any(|v| has_mode(v.get("gates"))))
}

fn lint_uses_mode(profile: &J) -> bool {
    profile
        .get("lint")
        .and_then(J::as_object)
        .is_some_and(|kinds| kinds.values().any(|entry| entry.get("mode").is_some()))
}

/// `gates[].network` values (§9 G-P8); omitted = `none`.
pub const NETWORK: &[&str] = &["none", "required"];

const TOP: &[&str] = &[
    "id",
    "capabilities",
    "gate_variants",
    "branching",
    "gates",
    "lint",
    "execution",
    "review",
    "review_angles",
    "skills",
    "architecture",
    "artifacts",
    "vocabulary",
    "commit_convention",
    "pr",
    "skill_sources",
    "test_paths",
    "test_config_paths",
    "judge_inputs",
    "provision",
    "retention",
];

/// Sections a `.local.yaml` override may name.
pub const OVERRIDABLE: &[&str] = &[
    "architecture",
    "branching",
    "commit_convention",
    "execution",
    "gates",
    "lint",
    "pr",
    "provision",
    "review",
    "review_angles",
    "test_paths",
    "test_config_paths",
    "judge_inputs",
];

fn list_of<'a>(
    cx: &Cx,
    node: &'a Node,
    path: &str,
    each: impl Fn(&Cx, &'a Node, &str) -> R<()>,
) -> R<()> {
    for (i, item) in seq(cx, node, path)?.iter().enumerate() {
        each(cx, item, &index(path, i))?;
    }
    Ok(())
}

fn globs(cx: &Cx, node: &Node, path: &str) -> R<()> {
    list_of(cx, node, path, |cx, n, p| rel_glob(cx, n, p).map(|_| ()))
}

fn texts(cx: &Cx, node: &Node, path: &str) -> R<()> {
    text_list(cx, node, path).map(|_| ())
}

/// Whether `s` is a `provision.gradle.ro_dep_cache` path: absolute or
/// `~/…`, no `.`/`..` component, no empty component beyond a trailing `/`
/// (§32.x feat/1a-jvm-android-verify).
pub fn is_ro_dep_cache_path(s: &str) -> bool {
    let rest = match (s.strip_prefix("~/"), s.strip_prefix('/')) {
        (Some(rest), _) | (None, Some(rest)) => rest,
        _ => return false,
    };
    let body = rest.trim_end_matches('/');
    !s.contains('\0')
        && !body.is_empty()
        && body.split('/').all(|c| !matches!(c, "." | ".."))
        && !body.contains("//")
}

/// The controller's own init script in the run Gradle home (§32.x
/// feat/1a-jvm-android-verify); a declared init script may not take its name.
pub const GRADLE_CONTROLLER_INIT: &str = "agent-flow-verify.gradle";

/// At most this many `provision.gradle.read_dirs` (§32.x feat/1b-stack-verify).
pub const READ_DIRS_MAX: usize = 16;

/// The `init.d` name of a declared init script (its basename) when it is
/// one Gradle reads there (`*.gradle`, `*.gradle.kts`).
pub fn init_script_name(path: &str) -> Option<&str> {
    let name = path.trim_end_matches('/').rsplit('/').next()?;
    let stem = name
        .strip_suffix(".gradle.kts")
        .or_else(|| name.strip_suffix(".gradle"))?;
    (!stem.is_empty() && !path.ends_with('/')).then_some(name)
}

/// `provision.gradle: {ro_dep_cache?, wrapper_dists?, init_scripts?,
/// read_dirs?, prefetch?}` — the JVM stack declaration (§32.x feat/1a-jvm-android-verify,
/// feat/1a-gradle-home-provision, feat/1b-stack-verify).
fn gradle(cx: &Cx, node: &Node, path: &str) -> R<()> {
    const PATH_RULE: &str = "must be an absolute path or ~/<path> without . or .. components";
    let o = obj(
        cx,
        node,
        path,
        &[
            "ro_dep_cache",
            "wrapper_dists",
            "init_scripts",
            "read_dirs",
            "prefetch",
        ],
    )?;
    // §32.x feat/1b-gradle-prefetch: the base-commit dependency prefetch, a boolean.
    if let Some(v) = o.get("prefetch") {
        boolean(cx, v, &o.at("prefetch"))?;
    }
    for key in ["ro_dep_cache", "wrapper_dists"] {
        if let Some(v) = o.get(key) {
            let at = o.at(key);
            let value = text(cx, v, &at)?;
            if !is_ro_dep_cache_path(value) {
                return Err(cx.err(v, &at, PATH_RULE));
            }
        }
    }
    if let Some(v) = o.get("read_dirs") {
        let at = o.at("read_dirs");
        let items = seq(cx, v, &at)?;
        if items.len() > READ_DIRS_MAX {
            return Err(cx.err(
                v,
                &at,
                format_args!("holds at most {READ_DIRS_MAX} directories"),
            ));
        }
        let mut seen: Vec<&str> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let at = index(&at, i);
            let value = text(cx, item, &at)?;
            if !is_ro_dep_cache_path(value) {
                return Err(cx.err(item, &at, PATH_RULE));
            }
            if seen.contains(&value) {
                return Err(cx.err(item, &at, "is listed twice"));
            }
            seen.push(value);
        }
    }
    if let Some(v) = o.get("init_scripts") {
        let at = o.at("init_scripts");
        let mut names: Vec<&str> = Vec::new();
        for (i, item) in seq(cx, v, &at)?.iter().enumerate() {
            let at = index(&at, i);
            let value = text(cx, item, &at)?;
            if !is_ro_dep_cache_path(value) {
                return Err(cx.err(item, &at, PATH_RULE));
            }
            let Some(name) = init_script_name(value) else {
                return Err(cx.err(
                    item,
                    &at,
                    "must name a Gradle init script (*.gradle or *.gradle.kts)",
                ));
            };
            if name == GRADLE_CONTROLLER_INIT || names.contains(&name) {
                return Err(cx.err(
                    item,
                    &at,
                    format_args!(
                        "init script name {name:?} is taken (names are unique and not {GRADLE_CONTROLLER_INIT:?})"
                    ),
                ));
            }
            names.push(name);
        }
    }
    Ok(())
}

/// Check one gate mapping and return its normalized form.
fn gate(cx: &Cx, node: &Node, path: &str, pid: &str) -> R<(String, J)> {
    mapping(cx, node, path)?;
    let observe = node.get("mode").and_then(Node::as_str) == Some("observe");
    let label = match node.get("id").and_then(Node::as_str) {
        Some(id) => format!("{path} ({pid}:{})", gate_display_id(id, observe)),
        None => path.to_owned(),
    };
    let o = obj(cx, node, &label, GATE_KEYS)?;
    let id = text(cx, o.req(cx, "id")?, &o.at("id"))?;
    let command_node = o.req(cx, "command")?;
    let command = text_list(cx, command_node, &o.at("command"))?;
    if command.is_empty() {
        return Err(cx.err(command_node, &o.at("command"), "must be a non-empty list"));
    }
    let required_specified = o.get("required").is_some();
    let required = match o.get("required") {
        Some(n) => boolean(cx, n, &o.at("required"))?,
        None => true,
    };
    let mode_val = match o.get("mode") {
        Some(n) => Some(one_of(cx, n, &o.at("mode"), GATE_MODES)?),
        None => None,
    };
    let mode = mode_val.unwrap_or(DEFAULT_GATE_MODE);
    if mode == "observe" && required_specified {
        let id = gate_display_id(id, true);
        cx.warn(format!(
            "gate '{id}' has mode: observe but required is also set (required is ignored in observe mode)"
        ));
    }
    let phase = match o.get("phase") {
        None => DEFAULT_PHASE,
        Some(n) => match &n.value {
            Value::Null => DEFAULT_PHASE,
            Value::Str(s) if s.trim().is_empty() => DEFAULT_PHASE,
            _ => one_of(cx, n, &o.at("phase"), PHASES)?,
        },
    };
    let execution = match o.get("execution") {
        Some(n) => one_of(cx, n, &o.at("execution"), &["local", "ci"])?,
        None => "local",
    };
    let mut out = serde_json::Map::new();
    match (execution, o.get("ci_check")) {
        ("ci", Some(n)) => {
            out.insert("ci_check".into(), J::from(text(cx, n, &o.at("ci_check"))?));
        }
        ("ci", None) => {
            return Err(cx.err(node, &o.at("ci_check"), "required when execution is ci"));
        }
        (_, Some(n)) => {
            return Err(cx.err(n, &o.at("ci_check"), "only allowed when execution is ci"));
        }
        (_, None) => {}
    }
    if let Some(n) = o.get("network") {
        // Closed, no blank default: an isolation typo never becomes the default.
        out.insert(
            "network".into(),
            J::from(one_of(cx, n, &o.at("network"), NETWORK)?),
        );
    }
    if let Some(n) = o.get("timeout_s") {
        out.insert(
            "timeout_s".into(),
            J::from(positive(cx, n, &o.at("timeout_s"))?),
        );
    }
    if let Some(m) = mode_val {
        out.insert("mode".into(), J::from(m));
    }
    out.insert("id".into(), J::from(id));
    out.insert("command".into(), J::from(command));
    out.insert("required".into(), J::from(required));
    out.insert("phase".into(), J::from(phase));
    out.insert("execution".into(), J::from(execution));
    Ok((id.to_owned(), J::Object(out)))
}

fn gates(cx: &Cx, node: &Node, path: &str, pid: &str) -> R<J> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (i, item) in seq(cx, node, path)?.iter().enumerate() {
        let (id, normalized) = gate(cx, item, &index(path, i), pid)?;
        if seen.contains(&id) {
            let at = item.get("id").unwrap_or(item);
            let id = gate_display_id(&id, normalized["mode"] == "observe");
            return Err(cx.err(
                at,
                &index(path, i),
                format_args!("duplicate gate id '{id}'"),
            ));
        }
        seen.push(id);
        out.push(normalized);
    }
    Ok(J::Array(out))
}

fn lint_entry(cx: &Cx, kind: &str, node: &Node, path: &str) -> R<J> {
    let mut allowed = vec!["mode", "required", "exclude"];
    match kind {
        "diff-check" => allowed.push("rules"),
        "size-limits" => allowed.extend(SIZE_LIMIT_KEYS),
        _ => {}
    }
    let mut out = serde_json::Map::new();
    let o = if matches!(node.value, Value::Null) {
        None
    } else {
        Some(obj(cx, node, path, &allowed)?)
    };
    let get = |key: &str| o.as_ref().and_then(|o| o.get(key));
    let at = |key: &str| format!("{path}.{key}");
    let required = match get("required") {
        Some(n) => boolean(cx, n, &at("required"))?,
        None => true,
    };
    if let Some(n) = get("mode") {
        let mode = one_of(cx, n, &at("mode"), GATE_MODES)?;
        if mode == "observe" && get("required").is_some() {
            cx.warn(format!(
                "lint '{kind}' has mode: observe but required is also set (required is ignored in observe mode)"
            ));
        }
        out.insert("mode".into(), J::from(mode));
    }
    out.insert("required".into(), J::from(required));
    let exclude = match get("exclude") {
        Some(n) => {
            let mut globs = Vec::new();
            for (i, item) in seq(cx, n, &at("exclude"))?.iter().enumerate() {
                globs.push(rel_glob(cx, item, &index(&at("exclude"), i))?);
            }
            globs
        }
        None => Vec::new(),
    };
    out.insert("exclude".into(), J::from(exclude));
    if kind == "diff-check" {
        let rules = match get("rules") {
            Some(n) => lint_rules(cx, n, &at("rules"))?,
            None => DIFF_CHECK_RULES.to_vec(),
        };
        out.insert("rules".into(), J::from(rules));
    }
    if kind == "size-limits" {
        for key in SIZE_LIMIT_KEYS {
            if let Some(n) = get(key) {
                out.insert(
                    key.into(),
                    J::from(int_range(cx, n, &at(key), 1, LIMIT_MAX)?),
                );
            }
        }
    }
    Ok(J::Object(out))
}

fn lint_rules(cx: &Cx, node: &Node, path: &str) -> R<Vec<&'static str>> {
    let items = seq(cx, node, path)?;
    if items.is_empty() {
        return Err(cx.err(node, path, "must be a non-empty list"));
    }
    let mut chosen = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let rule = one_of(cx, item, &index(path, i), &DIFF_CHECK_RULES)?;
        if chosen.contains(&rule) {
            return Err(cx.err(
                item,
                &index(path, i),
                format_args!("duplicate rule '{rule}'"),
            ));
        }
        chosen.push(rule);
    }
    Ok(DIFF_CHECK_RULES
        .into_iter()
        .filter(|rule| chosen.contains(rule))
        .collect())
}

fn lint(cx: &Cx, node: &Node, path: &str) -> R<J> {
    let o = obj(cx, node, path, &KINDS)?;
    let mut out = serde_json::Map::new();
    for kind in KINDS {
        if let Some(entry) = o.get(kind) {
            out.insert(kind.into(), lint_entry(cx, kind, entry, &o.at(kind))?);
        }
    }
    Ok(J::Object(out))
}

fn lint_complete(cx: &Cx, node: &Node) -> R<()> {
    let Some(entry) = node.get("lint").and_then(|l| l.get("size-limits")) else {
        return Ok(());
    };
    if SIZE_LIMIT_KEYS.iter().any(|key| entry.get(key).is_some()) {
        return Ok(());
    }
    Err(cx.err(
        entry,
        "lint.size-limits",
        format_args!("declare at least one of {}", SIZE_LIMIT_KEYS.join(", ")),
    ))
}

fn gate_variants(cx: &Cx, node: &Node, path: &str, pid: &str) -> R<J> {
    let mut out = Vec::new();
    for (i, item) in seq(cx, node, path)?.iter().enumerate() {
        let p = index(path, i);
        let o = obj(
            cx,
            item,
            &p,
            &["tool", "requires_files", "any_files", "gates"],
        )?;
        text(cx, o.req(cx, "tool")?, &o.at("tool"))?;
        for key in ["requires_files", "any_files"] {
            if let Some(n) = o.get(key) {
                globs(cx, n, &o.at(key))?;
            }
        }
        let normalized = gates(cx, o.req(cx, "gates")?, &o.at("gates"), pid)?;
        let mut variant = item.to_json();
        variant["gates"] = normalized;
        out.push(variant);
    }
    Ok(J::Array(out))
}

fn branching(cx: &Cx, node: &Node, path: &str) -> R<()> {
    let o = obj(
        cx,
        node,
        path,
        &[
            "strategy",
            "base",
            "integration",
            "worktree",
            "leader_tripwire",
            "naming",
            "worktree_setup",
        ],
    )?;
    if let Some(n) = o.get("strategy") {
        one_of(
            cx,
            n,
            &o.at("strategy"),
            &["release-first", "trunk", "gitflow"],
        )?;
    }
    for key in ["base", "integration"] {
        if let Some(n) = o.get(key) {
            text(cx, n, &o.at(key))?;
        }
    }
    if let Some(n) = o.get("worktree") {
        one_of(
            cx,
            n,
            &o.at("worktree"),
            &["required", "optional", "disabled"],
        )?;
    }
    if let Some(n) = o.get("leader_tripwire") {
        one_of(cx, n, &o.at("leader_tripwire"), &["all", "tracked-only"])?;
    }
    if let Some(n) = o.get("naming") {
        let p = o.at("naming");
        let naming = obj(
            cx,
            n,
            &p,
            &[
                "prefix",
                "slug_style",
                "slug_source",
                "max_slug_length",
                "examples",
                "slug_command",
            ],
        )?;
        if let Some(v) = naming.get("prefix") {
            crate::schema::string(cx, v, &naming.at("prefix"))?;
        }
        if let Some(v) = naming.get("slug_style") {
            one_of(
                cx,
                v,
                &naming.at("slug_style"),
                &["kebab-case", "snake_case"],
            )?;
        }
        if let Some(v) = naming.get("slug_source") {
            text(cx, v, &naming.at("slug_source"))?;
        }
        if let Some(v) = naming.get("max_slug_length") {
            positive(cx, v, &naming.at("max_slug_length"))?;
        }
        if let Some(v) = naming.get("examples") {
            texts(cx, v, &naming.at("examples"))?;
        }
        if let Some(v) = naming.get("slug_command") {
            let p = naming.at("slug_command");
            let hosts = obj(cx, v, &p, &["claude", "codex", "omp"])?;
            for entry in hosts.entries() {
                let argv = text_list(cx, &entry.value, &hosts.at(&entry.key))?;
                if argv.is_empty() {
                    return Err(cx.err(
                        &entry.value,
                        &hosts.at(&entry.key),
                        "must be a non-empty list",
                    ));
                }
            }
        }
    }
    if let Some(n) = o.get("worktree_setup") {
        let p = o.at("worktree_setup");
        let setup = obj(cx, n, &p, &["copy", "link_node_modules"])?;
        if let Some(v) = setup.get("copy") {
            globs(cx, v, &setup.at("copy"))?;
        }
        if let Some(v) = setup.get("link_node_modules") {
            boolean(cx, v, &setup.at("link_node_modules"))?;
        }
    }
    Ok(())
}

fn execution(cx: &Cx, node: &Node, path: &str) -> R<()> {
    let o = obj(cx, node, path, &["reviewers"])?;
    let Some(reviewers) = o.get("reviewers") else {
        return Ok(());
    };
    list_of(cx, reviewers, &o.at("reviewers"), |cx, rule, p| {
        let r = obj(cx, rule, p, &["match", "candidates"])?;
        if let Some(m) = r.get("match") {
            let m = obj(cx, m, &r.at("match"), &["phase", "angle"])?;
            for key in ["phase", "angle"] {
                if let Some(v) = m.get(key) {
                    text(cx, v, &m.at(key))?;
                }
            }
        }
        list_of(
            cx,
            r.req(cx, "candidates")?,
            &r.at("candidates"),
            |cx, c, p| {
                let c = obj(cx, c, p, &["provider", "model", "effort"])?;
                one_of(
                    cx,
                    c.req(cx, "provider")?,
                    &c.at("provider"),
                    &["claude", "codex"],
                )?;
                if let Some(v) = c.get("model") {
                    text(cx, v, &c.at("model"))?;
                }
                if let Some(v) = c.get("effort") {
                    one_of(cx, v, &c.at("effort"), &["low", "medium", "high", "xhigh"])?;
                }
                Ok(())
            },
        )
    })
}

fn review_angles(cx: &Cx, node: &Node, path: &str) -> R<()> {
    let mut seen: Vec<&str> = Vec::new();
    for (i, item) in seq(cx, node, path)?.iter().enumerate() {
        let p = index(path, i);
        let o = obj(
            cx,
            item,
            &p,
            &["id", "prompt", "requires", "task_terms", "path_globs"],
        )?;
        let id_node = o.req(cx, "id")?;
        let id = text(cx, id_node, &o.at("id"))?;
        if seen.contains(&id) {
            return Err(cx.err(
                id_node,
                &o.at("id"),
                format_args!("duplicate review angle id '{id}'"),
            ));
        }
        seen.push(id);
        text(cx, o.req(cx, "prompt")?, &o.at("prompt"))?;
        if let Some(v) = o.get("requires") {
            text(cx, v, &o.at("requires"))?;
        }
        if let Some(v) = o.get("task_terms") {
            texts(cx, v, &o.at("task_terms"))?;
        }
        if let Some(v) = o.get("path_globs") {
            texts(cx, v, &o.at("path_globs"))?;
        }
    }
    Ok(())
}

fn skills(cx: &Cx, node: &Node, path: &str) -> R<()> {
    let o = obj(cx, node, path, &["install", "required_review", "external"])?;
    if let Some(v) = o.get("install") {
        texts(cx, v, &o.at("install"))?;
    }
    if let Some(v) = o.get("required_review") {
        list_of(cx, v, &o.at("required_review"), |cx, g, p| {
            let g = obj(
                cx,
                g,
                p,
                &[
                    "group",
                    "skills",
                    "when",
                    "task_terms",
                    "path_globs",
                    "concerns",
                    "missing",
                ],
            )?;
            text(cx, g.req(cx, "group")?, &g.at("group"))?;
            texts(cx, g.req(cx, "skills")?, &g.at("skills"))?;
            for key in ["when", "missing"] {
                if let Some(v) = g.get(key) {
                    text(cx, v, &g.at(key))?;
                }
            }
            for key in ["task_terms", "path_globs", "concerns"] {
                if let Some(v) = g.get(key) {
                    texts(cx, v, &g.at(key))?;
                }
            }
            Ok(())
        })?;
    }
    if let Some(v) = o.get("external") {
        let p = o.at("external");
        let e = obj(
            cx,
            v,
            &p,
            &[
                "enabled",
                "required_max",
                "offered_max",
                "required_budget_bytes",
                "pins",
                "domains",
            ],
        )?;
        if let Some(v) = e.get("enabled") {
            boolean(cx, v, &e.at("enabled"))?;
        }
        for key in ["required_max", "offered_max", "required_budget_bytes"] {
            if let Some(v) = e.get(key) {
                uint(cx, v, &e.at(key))?;
            }
        }
        if let Some(v) = e.get("pins") {
            texts(cx, v, &e.at("pins"))?;
        }
        if let Some(v) = e.get("domains") {
            list_of(cx, v, &e.at("domains"), |cx, d, p| {
                let d = obj(cx, d, p, &["id", "terms", "path_globs", "phases"])?;
                text(cx, d.req(cx, "id")?, &d.at("id"))?;
                texts(cx, d.req(cx, "terms")?, &d.at("terms"))?;
                if let Some(v) = d.get("path_globs") {
                    texts(cx, v, &d.at("path_globs"))?;
                }
                if let Some(v) = d.get("phases") {
                    list_of(cx, v, &d.at("phases"), |cx, n, p| {
                        one_of(cx, n, p, &["implementation", "review"]).map(|_| ())
                    })?;
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn architecture(cx: &Cx, node: &Node, path: &str) -> R<()> {
    let o = obj(
        cx,
        node,
        path,
        &[
            "contract",
            "platform",
            "strict_when_roots_present",
            "activation_roots",
            "roles",
        ],
    )?;
    for key in ["contract", "platform"] {
        if let Some(v) = o.get(key) {
            text(cx, v, &o.at(key))?;
        }
    }
    if let Some(v) = o.get("strict_when_roots_present") {
        boolean(cx, v, &o.at("strict_when_roots_present"))?;
    }
    if let Some(v) = o.get("activation_roots") {
        globs(cx, v, &o.at("activation_roots"))?;
    }
    if let Some(v) = o.get("roles") {
        list_of(cx, v, &o.at("roles"), |cx, r, p| {
            let r = obj(
                cx,
                r,
                p,
                &[
                    "id",
                    "paths",
                    "modules",
                    "package_suffix",
                    "pair_with",
                    "forbidden",
                ],
            )?;
            text(cx, r.req(cx, "id")?, &r.at("id"))?;
            texts(cx, r.req(cx, "paths")?, &r.at("paths"))?;
            for key in ["modules", "forbidden"] {
                if let Some(v) = r.get(key) {
                    texts(cx, v, &r.at(key))?;
                }
            }
            for key in ["package_suffix", "pair_with"] {
                if let Some(v) = r.get(key) {
                    text(cx, v, &r.at(key))?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn enum_fields(cx: &Cx, node: &Node, path: &str, fields: &[(&str, &[&str])]) -> R<()> {
    let keys: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
    let o = obj(cx, node, path, &keys)?;
    for (key, allowed) in fields {
        if let Some(v) = o.get(key) {
            if allowed.is_empty() {
                text(cx, v, &o.at(key))?;
            } else {
                one_of(cx, v, &o.at(key), allowed)?;
            }
        }
    }
    Ok(())
}

/// Check one top-level section; returns its normalized JSON.
fn section(cx: &Cx, key: &str, node: &Node, pid: &str) -> R<J> {
    let path = key;
    match key {
        "gates" => return gates(cx, node, path, pid),
        "lint" => return lint(cx, node, path),
        "gate_variants" => return gate_variants(cx, node, path, pid),
        "id" => {
            text(cx, node, path)?;
        }
        "capabilities" => texts(cx, node, path)?,
        "branching" => branching(cx, node, path)?,
        "execution" => execution(cx, node, path)?,
        "review_angles" => review_angles(cx, node, path)?,
        "skills" => skills(cx, node, path)?,
        "architecture" => architecture(cx, node, path)?,
        "artifacts" => {
            let levels: &[&str] = &["required", "optional", "skip"];
            enum_fields(
                cx,
                node,
                path,
                &[("prd", levels), ("adr", levels), ("slice_plan", levels)],
            )?;
        }
        "vocabulary" => enum_fields(cx, node, path, &[("prd", &[]), ("adr", &[])])?,
        "commit_convention" => enum_fields(
            cx,
            node,
            path,
            &[
                ("style", &["conventional", "tagged", "freeform"]),
                ("co_author", &["include", "skip"]),
            ],
        )?,
        "pr" => enum_fields(
            cx,
            node,
            path,
            &[
                ("target_branch", &[]),
                ("merge_strategy", &["squash", "rebase", "merge"]),
            ],
        )?,
        "skill_sources" => list_of(cx, node, path, |cx, s, p| {
            let s = obj(cx, s, p, &["id", "kind", "install_hint", "roots"])?;
            text(cx, s.req(cx, "id")?, &s.at("id"))?;
            one_of(cx, s.req(cx, "kind")?, &s.at("kind"), &["host-managed"])?;
            if let Some(v) = s.get("install_hint") {
                text(cx, v, &s.at("install_hint"))?;
            }
            if let Some(v) = s.get("roots") {
                texts(cx, v, &s.at("roots"))?;
            }
            Ok(())
        })?,
        "test_paths" | "test_config_paths" | "judge_inputs" => globs(cx, node, path)?,
        "provision" => {
            let o = obj(cx, node, path, &["packages", "gradle"])?;
            if let Some(v) = o.get("packages") {
                texts(cx, v, &o.at("packages"))?;
            }
            if let Some(v) = o.get("gradle") {
                gradle(cx, v, &o.at("gradle"))?;
            }
        }
        "review" => {
            let o = obj(
                cx,
                node,
                path,
                &["require_full_coverage", "exclude", "rules"],
            )?;
            if let Some(v) = o.get("require_full_coverage") {
                crate::schema::boolean(cx, v, &o.at("require_full_coverage"))?;
            }
            if let Some(v) = o.get("exclude") {
                globs(cx, v, &o.at("exclude"))?;
            }
            if let Some(v) = o.get("rules") {
                crate::review_rules::validate_rule_entries(cx, v, &o.at("rules"))?;
            }
        }
        "retention" => {
            let o = obj(cx, node, path, &["runs_days", "transcripts_days"])?;
            for key in ["runs_days", "transcripts_days"] {
                if let Some(v) = o.get(key) {
                    positive(cx, v, &o.at(key))?;
                }
            }
        }
        other => unreachable!("section {other} is not in the allow-list"),
    }
    Ok(node.to_json())
}

fn cross_checks(cx: &Cx, node: &Node) -> R<()> {
    let integration = node.get("branching").and_then(|b| b.get("integration"));
    let target = node.get("pr").and_then(|p| p.get("target_branch"));
    if let (Some(i), Some(t)) = (integration, target)
        && i.as_str() != t.as_str()
    {
        let (integ, target) = (i.as_str().unwrap_or(""), t.as_str().unwrap_or(""));
        // Report in the file that made them differ: the later source.
        return Err(if i.src > t.src {
            cx.err(
                i,
                "branching.integration",
                format_args!("'{integ}' must equal pr.target_branch '{target}'"),
            )
        } else {
            cx.err(
                t,
                "pr.target_branch",
                format_args!("'{target}' must equal branching.integration '{integ}'"),
            )
        });
    }
    Ok(())
}

/// Check a whole profile and return its normalized JSON (gates with their
/// defaults spelled out). `expect_id` is the id its file name implies.
pub fn validate(cx: &Cx, node: &Node, expect_id: Option<&str>) -> R<J> {
    let o = obj(cx, node, "", TOP)?;
    let id_node = o.req(cx, "id")?;
    let id = text(cx, id_node, "id")?;
    if let Some(want) = expect_id
        && id != want
    {
        return Err(cx.err(
            id_node,
            "id",
            format_args!("'{id}' does not match the file name '{want}'"),
        ));
    }
    let mut out = serde_json::Map::new();
    for entry in o.entries() {
        out.insert(
            entry.key.clone(),
            section(cx, &entry.key, &entry.value, id)?,
        );
    }
    cross_checks(cx, node)?;
    lint_complete(cx, node)?;
    Ok(J::Object(out))
}

/// Check a `.local.yaml` override on its own: only overridable sections,
/// each with the profile schema. `pid` labels gates.
pub fn validate_override(cx: &Cx, node: &Node, pid: &str) -> R<J> {
    let entries = mapping(cx, node, "")?;
    for entry in entries {
        if !OVERRIDABLE.contains(&entry.key.as_str()) {
            return Err(cx.err_at(
                node.src,
                entry.line,
                &entry.key,
                "not overridable in a .local.yaml",
            ));
        }
        section(cx, &entry.key, &entry.value, pid)?;
    }
    Ok(node.to_json())
}

/// Deep-merge `over` into `base`: mappings key by key, everything else
/// replaced. Merged nodes keep their own source and line.
pub fn merge(base: &mut Node, over: &Node) {
    match (&mut base.value, &over.value) {
        (Value::Map(entries), Value::Map(overs)) => {
            for o in overs {
                match entries.iter_mut().find(|e| e.key == o.key) {
                    Some(e)
                        if matches!(e.value.value, Value::Map(_))
                            && matches!(o.value.value, Value::Map(_)) =>
                    {
                        merge(&mut e.value, &o.value);
                    }
                    Some(e) => {
                        e.line = o.line;
                        e.value = o.value.clone();
                    }
                    None => entries.push(o.clone()),
                }
            }
        }
        _ => *base = over.clone(),
    }
}

/// The profile id a file name implies: `<id>.yaml`, `<id>.local.yaml`,
/// `<id>@<stack>.local.yaml`.
pub fn id_from_file_name(name: &str) -> &str {
    let stem = name
        .strip_suffix(".local.yaml")
        .or_else(|| name.strip_suffix(".yaml"))
        .or_else(|| name.strip_suffix(".yml"))
        .unwrap_or(name);
    stem.split('@').next().unwrap_or(stem)
}

/// One profile-family file: its label in diagnostics and its bytes.
pub struct Source {
    pub label: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub id: String,
    /// `project` (`.agent-flow/profiles/<id>.yaml`) or `catalog` (embedded kit profile).
    pub source: &'static str,
    pub path: String,
    /// sha256 of the profile file's raw bytes.
    pub digest: String,
    pub overrides: Vec<String>,
    pub local_override_digest: Option<String>,
    pub profile: J,
    pub uses_gate_mode: bool,
}

pub fn no_such_profile(id: &str) -> String {
    format!("no such profile '{id}' (catalog or .agent-flow/profiles/{id}.yaml)")
}

/// Resolve profile `id` (design §32.7): the project file
/// `.agent-flow/profiles/<id>.yaml` when it exists (install's editable copy
/// of the catalog, or a custom profile), otherwise the embedded catalog;
/// then the overrides in order (`local`, then `stack_local`).
pub fn resolve(
    id: &str,
    catalog: Option<Source>,
    project: Option<Source>,
    local: Option<Source>,
    stack_local: Option<Source>,
) -> R<Resolved> {
    let (source, base) = match (project, catalog) {
        (Some(p), _) => ("project", p),
        (None, Some(c)) => ("catalog", c),
        (None, None) => return Err(DeclError::bare(no_such_profile(id))),
    };
    let mut cx = Cx::new();
    let src = cx.add(base.label.clone());
    let mut tree = yaml::load(&base.bytes, &base.label, src)?;
    let plain = validate(&cx, &tree, Some(id))?;
    let mut any_uses_gate_mode = uses_gate_mode(&plain);
    let mut overrides = Vec::new();
    for over in [local, stack_local].into_iter().flatten() {
        let src = cx.add(over.label.clone());
        let node = yaml::load(&over.bytes, &over.label, src)?;
        let over_json = validate_override(&cx, &node, id)?;
        any_uses_gate_mode |= uses_gate_mode(&over_json);
        merge(&mut tree, &node);
        overrides.push(over.label);
    }
    let (profile, local_override_digest) = if overrides.is_empty() {
        (plain, None)
    } else {
        let merged = validate(&cx, &tree, Some(id))?;
        any_uses_gate_mode |= uses_gate_mode(&merged);
        let digest = canonical_digest(&merged);
        (merged, Some(digest))
    };
    Ok(Resolved {
        id: id.to_owned(),
        source,
        path: base.label,
        digest: sha256_hex(&base.bytes),
        overrides,
        local_override_digest,
        profile,
        uses_gate_mode: any_uses_gate_mode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str) -> Result<J, String> {
        let mut cx = Cx::new();
        let src = cx.add("p.yaml");
        let node = yaml::load(text.as_bytes(), "p.yaml", src).map_err(|e| e.to_string())?;
        validate(&cx, &node, Some("p")).map_err(|e| e.to_string())
    }

    #[test]
    fn gate_defaults_are_spelled_out() {
        let v = check("id: p\ngates:\n  - {id: t, command: [pytest]}\n").unwrap();
        assert_eq!(
            v["gates"][0],
            serde_json::json!({"id": "t", "command": ["pytest"], "required": true,
                               "phase": "pre-commit", "execution": "local"})
        );
        assert!(!uses_gate_mode(&v));
    }

    #[test]
    fn gate_mode_observe_and_warning_on_required() {
        let mut cx = Cx::new();
        let src = cx.add("p.yaml");
        let text = "id: p\ngates:\n  - {id: t, command: [pytest], mode: observe, required: true}\n";
        let node = yaml::load(text.as_bytes(), "p.yaml", src).unwrap();
        let v = validate(&cx, &node, Some("p")).unwrap();
        assert_eq!(v["gates"][0]["mode"], "observe");
        assert!(uses_gate_mode(&v));
        assert!(!gate_is_required(&v["gates"][0], true));
        assert!(gate_is_required(&v["gates"][0], false));
        assert_eq!(cx.warnings().len(), 1);
        assert!(cx.warnings()[0].contains("has mode: observe but required is also set"));

        let mut cx_plain = Cx::new();
        let src_plain = cx_plain.add("p.yaml");
        let text_plain = "id: p\ngates:\n  - {id: t, command: [pytest], mode: observe}\n";
        let node_plain = yaml::load(text_plain.as_bytes(), "p.yaml", src_plain).unwrap();
        let v_plain = validate(&cx_plain, &node_plain, Some("p")).unwrap();
        assert_eq!(v_plain["gates"][0]["mode"], "observe");
        assert!(cx_plain.warnings().is_empty());

        let mut cx_enf = Cx::new();
        let src_enf = cx_enf.add("p.yaml");
        let text_enf = "id: p\ngates:\n  - {id: t, command: [pytest], mode: enforce}\n";
        let node_enf = yaml::load(text_enf.as_bytes(), "p.yaml", src_enf).unwrap();
        let v_enf = validate(&cx_enf, &node_enf, Some("p")).unwrap();
        assert_eq!(v_enf["gates"][0]["mode"], "enforce");
        assert!(uses_gate_mode(&v_enf));
        assert!(gate_is_required(&v_enf["gates"][0], true));
        assert!(cx_enf.warnings().is_empty());

        assert!(check("id: p\ngates:\n  - {id: t, command: [pytest], mode: warn}\n").is_err());
        assert!(check("id: p\ngates:\n  - {id: t, command: [pytest], timeout: 2}\n").is_err());
    }

    #[test]
    fn omitting_mode_preserves_legacy_local_override_digest() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let resolved = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                "id: p\ngates:\n  - {id: t, command: [pytest]}\n",
            )),
            Some(src(
                "p.local.yaml",
                "gates:\n  - {id: t, command: [pytest, -q]}\n",
            )),
            None,
        )
        .unwrap();
        let legacy_json = serde_json::json!({
            "id": "p",
            "gates": [{
                "id": "t",
                "command": ["pytest", "-q"],
                "required": true,
                "phase": "pre-commit",
                "execution": "local",
            }],
        });
        assert!(!uses_gate_mode(&resolved.profile));
        assert_eq!(
            resolved.local_override_digest,
            Some(canonical_digest(&legacy_json))
        );
    }

    #[test]
    fn gate_network_is_closed_and_only_spelled_when_declared() {
        let v =
            check("id: p\ngates:\n  - {id: t, command: [pytest], network: required}\n").unwrap();
        assert_eq!(v["gates"][0]["network"], "required");
        let v = check("id: p\ngates:\n  - {id: t, command: [pytest], network: none}\n").unwrap();
        assert_eq!(v["gates"][0]["network"], "none");
        let v = check("id: p\ngates:\n  - {id: t, command: [pytest]}\n").unwrap();
        assert!(v["gates"][0].get("network").is_none());
        for bad in ["null", "''", "inherit", "[none]"] {
            let text = format!("id: p\ngates:\n  - {{id: t, command: [pytest], network: {bad}}}\n");
            let error = check(&text).unwrap_err();
            assert!(
                error.contains("must be one of none, required"),
                "{bad}: {error}"
            );
        }
    }

    #[test]
    fn ro_dep_cache_is_absolute_or_home_relative_without_dot_components() {
        for good in ["/var/cache/g", "~/.gradle/caches", "/a/b/", "~/x"] {
            assert!(is_ro_dep_cache_path(good), "{good}");
        }
        for bad in [
            "", "/", "~", "~/", "rel/x", "./x", "/a/../b", "/a/./b", "~/..", "/a//b", "~user/x",
        ] {
            assert!(!is_ro_dep_cache_path(bad), "{bad}");
        }
        let v = check("id: p\nprovision:\n  gradle: {ro_dep_cache: ~/.gradle/caches}\n").unwrap();
        assert_eq!(v["provision"]["gradle"]["ro_dep_cache"], "~/.gradle/caches");
        assert!(check("id: p\nprovision:\n  gradle: {cache: /x}\n").is_err());
    }

    #[test]
    fn init_scripts_are_gradle_names_unique_and_not_the_controllers() {
        assert_eq!(
            init_script_name("~/.gradle/init.d/m.gradle.kts"),
            Some("m.gradle.kts")
        );
        assert_eq!(init_script_name("/etc/g/init.gradle"), Some("init.gradle"));
        for bad in ["/a/m.txt", "/a/.gradle", "/a/m.gradle/", "/a/.gradle.kts"] {
            assert_eq!(init_script_name(bad), None, "{bad}");
        }
        assert!(
            check("id: p\nprovision:\n  gradle: {init_scripts: [/a/x.gradle, ~/y.gradle.kts]}\n")
                .is_ok()
        );
        for bad in [
            "[/a/x.gradle, /b/x.gradle]",
            "[/a/agent-flow-verify.gradle]",
            "[rel/x.gradle]",
            "/a/x.gradle",
        ] {
            let text = format!("id: p\nprovision:\n  gradle: {{init_scripts: {bad}}}\n");
            assert!(check(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn lint_is_absent_from_the_normal_form_unless_declared() {
        let plain = check("id: p\ngates: [{id: a, command: [x]}]\n").unwrap();
        assert!(plain.get("lint").is_none());
        assert!(!uses_gate_mode(&plain));
    }

    #[test]
    fn lint_entries_spell_every_pinned_parameter_out() {
        let text = "id: p\nlint:\n  diff-check: {}\n  size-limits: {max_line_length: 120}\n  secret-scan:\n";
        let got = check(text).unwrap();
        assert_eq!(
            got["lint"],
            serde_json::json!({
                "diff-check": {"required": true, "exclude": [],
                    "rules": ["trailing_whitespace", "space_before_tab", "conflict_marker",
                              "missing_final_newline", "crlf"]},
                "size-limits": {"required": true, "exclude": [], "max_line_length": 120},
                "secret-scan": {"required": true, "exclude": []},
            })
        );
    }

    #[test]
    fn lint_rules_are_normalized_to_the_canonical_order_and_mode_marks_gate_mode_use() {
        let text = "id: p\nlint:\n  diff-check:\n    mode: observe\n    rules: [crlf, trailing_whitespace]\n";
        let got = check(text).unwrap();
        assert_eq!(
            got["lint"]["diff-check"]["rules"],
            serde_json::json!(["trailing_whitespace", "crlf"])
        );
        assert!(uses_gate_mode(&got));
    }

    #[test]
    fn lint_is_closed_unknown_kinds_keys_rules_and_bad_limits_are_refused() {
        for (text, needle) in [
            ("id: p\nlint:\n  style: {}\n", "style"),
            ("id: p\nlint:\n  diff-check: {command: [x]}\n", "command"),
            (
                "id: p\nlint:\n  secret-scan: {max_line_length: 5}\n",
                "max_line_length",
            ),
            (
                "id: p\nlint:\n  diff-check: {rules: [tabs]}\n",
                "must be one of",
            ),
            ("id: p\nlint:\n  diff-check: {rules: []}\n", "non-empty"),
            (
                "id: p\nlint:\n  diff-check: {rules: [crlf, crlf]}\n",
                "duplicate rule",
            ),
            (
                "id: p\nlint:\n  size-limits: {max_file_lines: 0}\n",
                "between",
            ),
            (
                "id: p\nlint:\n  size-limits: {max_file_lines: -1}\n",
                "between",
            ),
            (
                "id: p\nlint:\n  size-limits: {max_file_lines: many}\n",
                "integer",
            ),
            ("id: p\nlint:\n  size-limits: {}\n", "at least one"),
            (
                "id: p\nlint:\n  diff-check: {exclude: [/abs]}\n",
                "relative",
            ),
            (
                "id: p\nlint:\n  diff-check: {required: maybe}\n",
                "true or false",
            ),
            (
                "id: p\nlint:\n  diff-check: {mode: shadow}\n",
                "must be one of",
            ),
        ] {
            let err = check(text).expect_err(text);
            assert!(err.contains(needle), "{text}: {err}");
        }
    }

    #[test]
    fn a_local_override_adds_lint_without_restating_gates_and_merges_per_kind() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let resolved = resolve(
            "p",
            None,
            Some(src("p.yaml", "id: p\ngates: [{id: a, command: [x]}]\nlint:\n  size-limits: {max_file_lines: 500}\n")),
            Some(src("p.local.yaml", "lint:\n  size-limits: {max_line_length: 100, mode: observe}\n  secret-scan: {}\n")),
            None,
        )
        .unwrap();
        assert_eq!(resolved.profile["gates"][0]["id"], "a");
        assert_eq!(
            resolved.profile["lint"]["size-limits"],
            serde_json::json!({"required": true, "exclude": [], "mode": "observe",
                               "max_file_lines": 500, "max_line_length": 100})
        );
        assert!(resolved.profile["lint"]["secret-scan"].is_object());
        assert!(resolved.uses_gate_mode);
    }

    #[test]
    fn overrides_merge_mappings_and_replace_lists() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let resolved = resolve(
            "p",
            None,
            Some(src("p.yaml", "id: p\nbranching: {base: main, integration: main}\ngates: [{id: a, command: [x]}]\n")),
            Some(src("p.local.yaml", "branching: {base: dev}\ngates: [{id: b, command: [y]}]\n")),
            None,
        )
        .unwrap();
        assert_eq!(
            resolved.profile["branching"],
            serde_json::json!({"base": "dev", "integration": "main"})
        );
        assert_eq!(resolved.profile["gates"][0]["id"], "b");
        assert_eq!(resolved.profile["gates"].as_array().unwrap().len(), 1);
        assert_eq!(
            resolved.local_override_digest,
            Some(canonical_digest(&resolved.profile))
        );
    }

    #[test]
    fn overrides_allow_provision_section() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let resolved = resolve(
            "spring",
            Some(src("spring.yaml", "id: spring\ngates: [{id: test, command: [./gradlew, test]}]\n")),
            None,
            Some(src(
                "spring.local.yaml",
                "provision:\n  gradle:\n    ro_dep_cache: ~/.gradle/caches\n    wrapper_dists: ~/.gradle/wrapper/dists\n",
            )),
            None,
        )
        .unwrap();
        assert_eq!(
            resolved.profile["provision"]["gradle"]["ro_dep_cache"],
            "~/.gradle/caches"
        );
        assert_eq!(
            resolved.profile["provision"]["gradle"]["wrapper_dists"],
            "~/.gradle/wrapper/dists"
        );
        assert!(
            resolve(
                "spring",
                Some(src("spring.yaml", "id: spring\n")),
                None,
                Some(src(
                    "spring.local.yaml",
                    "provision:\n  gradle: {bogus: /x}\n"
                )),
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn file_names_imply_the_profile_id() {
        assert_eq!(id_from_file_name("python.yaml"), "python");
        assert_eq!(id_from_file_name("python.local.yaml"), "python");
        assert_eq!(id_from_file_name("python@api.local.yaml"), "python");
    }

    #[test]
    fn uses_gate_mode_tracks_base_and_overridden_layers() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let base_with_mode = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                "id: p\ngates:\n  - {id: obs, command: [pytest], mode: observe}\n",
            )),
            None,
            Some(src(
                "p@default.local.yaml",
                "gates:\n  - {id: t, command: [pytest]}\n",
            )),
        )
        .unwrap();
        assert!(!uses_gate_mode(&base_with_mode.profile));
        assert!(base_with_mode.uses_gate_mode);

        let local_with_mode = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                "id: p\ngates:\n  - {id: t, command: [pytest]}\n",
            )),
            Some(src(
                "p.local.yaml",
                "gates:\n  - {id: obs, command: [pytest], mode: observe}\n",
            )),
            Some(src(
                "p@default.local.yaml",
                "gates:\n  - {id: t, command: [pytest, -q]}\n",
            )),
        )
        .unwrap();
        assert!(!uses_gate_mode(&local_with_mode.profile));
        assert!(local_with_mode.uses_gate_mode);

        let no_mode = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                "id: p\ngates:\n  - {id: t, command: [pytest]}\n",
            )),
            Some(src(
                "p.local.yaml",
                "gates:\n  - {id: t, command: [pytest, -q]}\n",
            )),
            None,
        )
        .unwrap();
        assert!(!uses_gate_mode(&no_mode.profile));
        assert!(!no_mode.uses_gate_mode);
    }

    #[test]
    fn judge_inputs_is_accepted_overridable_and_changes_digests() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let base_only = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                "id: p\nbranching: {base: main, integration: main}\njudge_inputs: [tools/**]\n",
            )),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            base_only.profile["judge_inputs"],
            serde_json::json!(["tools/**"])
        );
        let overridden = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                "id: p\nbranching: {base: main, integration: main}\njudge_inputs: [tools/**]\n",
            )),
            Some(src("p.local.yaml", "judge_inputs: [scripts/**]\n")),
            None,
        )
        .unwrap();
        assert_eq!(
            overridden.profile["judge_inputs"],
            serde_json::json!(["scripts/**"])
        );
        assert_eq!(overridden.digest, base_only.digest);
        assert_ne!(overridden.local_override_digest, Some(base_only.digest));
        assert_eq!(
            overridden.local_override_digest,
            Some(canonical_digest(&overridden.profile))
        );
    }

    #[test]
    fn review_section_is_accepted_overridable_and_validated() {
        let src = |label: &str, text: &str| Source {
            label: label.to_owned(),
            bytes: text.as_bytes().to_vec(),
        };
        let resolved = resolve(
            "p",
            None,
            Some(src(
                "p.yaml",
                concat!(
                    "id: p\n",
                    "branching: {base: main, integration: main}\n",
                    "review:\n",
                    "  require_full_coverage: true\n",
                    "  exclude: [dist/**]\n",
                    "  rules:\n",
                    "    - path: \"**/*.rs\"\n",
                    "      rule: \"Check error propagation\"\n",
                    "      merge_system_rule: true\n",
                ),
            )),
            Some(src(
                "p.local.yaml",
                "review:\n  require_full_coverage: false\n",
            )),
            None,
        )
        .unwrap();
        let cfg = crate::review_rules::profile_review_config(&resolved.profile);
        assert!(!cfg.require_full_coverage);
        assert_eq!(cfg.exclude, vec!["dist/**"]);
        assert_eq!(cfg.rules.len(), 1);
        assert!(cfg.rules[0].merge_system_rule);

        let bad = resolve(
            "p",
            None,
            Some(src("p.yaml", "id: p\nreview:\n  unknown_key: true\n")),
            None,
            None,
        );
        assert!(bad.is_err());
    }
}
