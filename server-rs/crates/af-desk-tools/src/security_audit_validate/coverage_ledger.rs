use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use serde_json::{Map, Value};

use super::common::{
    ErrorList, MAX_NESTING_DEPTH, MAX_VALIDATION_ERRORS, arr_of, cmp_utf16, deep_equal,
    encode_canonical_ref, is_canonical_ref, is_owned_artifact_path, is_safe_agent_id,
    is_safe_relative_path, is_text, is_valid_fingerprint, is_visible_text, json_integer_f64,
    read_file_within_limit, safe_quote_opt, safe_quote_str, str_of,
};

pub const MAX_UNITS: usize = 10_000;
pub const MAX_COLLECTION_ITEMS: usize = 1_000;
pub const MAX_OBJECT_FIELDS: usize = 1_000;
pub const MAX_PREFLIGHT_VALUES: usize = 500_000;
const MAX_COVERAGE_ID_LENGTH: usize = 65_536;

const REQUIRED_FIELDS: &str = "coverage_id canonical_refs surface boundary subsystem attack_class starting_paths ordinary_attack_class_block selected_companion_blocks excluded_blocks prior_status attempts wave status agent_id reviewed_paths local_checks result_fingerprints unresolved";
const REF_FIELDS: [&str; 4] = ["surface", "boundary", "subsystem", "attack_class"];
const ATTEMPT_FIELDS: &str = "wave status agent_id reviewed_paths local_checks result_fingerprints unresolved reassignment_reason";
const CHECK_FIELDS: &str = "agent_id reviewed_paths invariant method result artifact";
const STATUSES: &str =
    "planned not_applicable out_of_scope in_progress covered candidate blocked deferred";
const PRIOR_STATUSES: &str = "new prior_confirmed_same_source prior_confirmed_changed_source prior_needs_validation prior_deferred prior_blocked prior_out_of_scope prior_covered_same_source prior_covered_changed_source prior_rejected_claim_changed none";

type SemanticTuple = (String, String, String, String, Option<String>);

#[derive(Clone, Copy)]
enum ArrayRule {
    Text,
    Paths,
    NonEmptyPaths,
    Fingerprints,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CState {
    FirstOrEnd,
    Next,
    Colon,
    Value,
    CommaOrEnd,
}

struct Frame {
    is_array: bool,
    state: CState,
    count: usize,
    top_level: bool,
}

struct Scope<'a> {
    base: &'a str,
    errs: &'a mut ErrorList,
}

impl<'a> Scope<'a> {
    fn new(base: &'a str, errs: &'a mut ErrorList) -> Self {
        Self { base, errs }
    }

    fn err(&mut self, suffix: impl AsRef<str>) {
        self.errs.push(format!("{}{}", self.base, suffix.as_ref()));
    }

    fn err_if(&mut self, bad: bool, suffix: &str) {
        if bad {
            self.err(suffix);
        }
    }

    fn missing(&mut self, obj: &Map<String, Value>, fields: &str) {
        for f in fields.split(' ') {
            if !obj.contains_key(f) {
                self.err(format!(": missing required field {}", safe_quote_str(f)));
            }
        }
    }

    fn str_arr(&mut self, obj: &Map<String, Value>, key: &str, rule: ArrayRule) {
        let loc = format!("{}.{key}", self.base);
        let Some(arr) = arr_of(obj, key) else {
            self.errs.push(format!("{loc}: expected array"));
            return;
        };
        let is_path = matches!(rule, ArrayRule::Paths | ArrayRule::NonEmptyPaths);
        if matches!(rule, ArrayRule::NonEmptyPaths) && arr.is_empty() {
            self.errs.push(format!("{loc}: must not be empty"));
        }
        if arr.len() > MAX_COLLECTION_ITEMS {
            self.errs
                .push(format!("{loc}: exceeds {MAX_COLLECTION_ITEMS} entries"));
        }
        let mut seen = HashSet::new();
        for (i, entry) in arr.iter().take(MAX_COLLECTION_ITEMS).enumerate() {
            let eloc = format!("{loc}[{i}]");
            let ok = if is_path {
                is_safe_relative_path(Some(entry))
            } else {
                is_text(Some(entry))
            };
            if !ok {
                let kind = if is_path {
                    "repository-relative path"
                } else {
                    "text"
                };
                self.errs.push(format!("{eloc}: invalid {kind}"));
            }
            if let Some(s) = entry.as_str() {
                if matches!(rule, ArrayRule::Fingerprints) && !is_valid_fingerprint(s) {
                    self.errs.push(format!("{eloc}: invalid fingerprint"));
                }
                if !seen.insert(s) {
                    self.errs.push(format!("{eloc}: duplicate entry"));
                }
            }
        }
    }
}

fn fail(msg: impl AsRef<str>) -> Result<(), String> {
    Err(format!("input {}", msg.as_ref()))
}

fn begin_val(frames: &mut [Frame], root_done: &mut bool, vals: &mut usize) -> Result<(), String> {
    match frames.last_mut() {
        None if *root_done => return fail("has malformed JSON structure"),
        None => *root_done = true,
        Some(f) if f.is_array => {
            if !matches!(f.state, CState::FirstOrEnd | CState::Next) {
                return fail("has malformed JSON array structure");
            }
            f.count += 1;
            let (lim, kind) = if f.top_level {
                (MAX_UNITS, "top-level unit")
            } else {
                (MAX_COLLECTION_ITEMS, "item array")
            };
            if f.count > lim {
                return fail(format!("exceeds {lim} {kind} limit"));
            }
            f.state = CState::CommaOrEnd;
        }
        Some(f) if f.state == CState::Value => f.state = CState::CommaOrEnd,
        Some(_) => return fail("has malformed JSON object structure"),
    }
    *vals += 1;
    if *vals > MAX_PREFLIGHT_VALUES {
        return fail(format!("exceeds {MAX_PREFLIGHT_VALUES} total value limit"));
    }
    Ok(())
}

pub fn preflight_json_text(contents: &str) -> Result<(), String> {
    let mut frames: Vec<Frame> = Vec::new();
    let (mut root_done, mut in_str, mut esc, mut vals) = (false, false, false, 0usize);
    let bytes = contents.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        match b {
            b'"' => {
                if let Some(f) = frames.last_mut()
                    && !f.is_array
                    && matches!(f.state, CState::FirstOrEnd | CState::Next)
                {
                    f.count += 1;
                    if f.count > MAX_OBJECT_FIELDS {
                        return fail(format!("exceeds {MAX_OBJECT_FIELDS} field object limit"));
                    }
                    f.state = CState::Colon;
                } else {
                    begin_val(&mut frames, &mut root_done, &mut vals)?;
                }
                in_str = true;
            }
            b'[' | b'{' => {
                let is_array = b == b'[';
                begin_val(&mut frames, &mut root_done, &mut vals)?;
                if frames.len() >= MAX_NESTING_DEPTH {
                    return fail(format!("exceeds nesting depth limit {MAX_NESTING_DEPTH}"));
                }
                let top_level = is_array && frames.is_empty();
                frames.push(Frame {
                    is_array,
                    state: CState::FirstOrEnd,
                    count: 0,
                    top_level,
                });
            }
            b']' | b'}' => {
                let is_array = b == b']';
                let Some(f) = frames.last().filter(|f| f.is_array == is_array) else {
                    return fail("has mismatched JSON containers");
                };
                if !matches!(f.state, CState::FirstOrEnd | CState::CommaOrEnd) {
                    let kind = if is_array { "array" } else { "object" };
                    return fail(format!("has malformed JSON {kind} structure"));
                }
                frames.pop();
            }
            b':' => match frames.last_mut() {
                Some(f) if !f.is_array && f.state == CState::Colon => f.state = CState::Value,
                _ => return fail("has malformed JSON object structure"),
            },
            b',' => match frames.last_mut() {
                Some(f) if f.state == CState::CommaOrEnd => f.state = CState::Next,
                _ => return fail("has malformed JSON collection structure"),
            },
            _ => {
                begin_val(&mut frames, &mut root_done, &mut vals)?;
                while i < bytes.len() && !b" \t\r\n,:[]{}\"".contains(&bytes[i]) {
                    i += 1;
                }
            }
        }
    }
    if in_str {
        fail("has an unterminated JSON string")
    } else if !frames.is_empty() {
        fail("has truncated JSON structure")
    } else if !root_done {
        fail("has no JSON value")
    } else {
        Ok(())
    }
}

fn preflight_document(root: &Value) -> ErrorList {
    let mut e = ErrorList::default();
    let mut stack = vec![(root, 0usize, "$".to_string())];
    let mut visited = 0usize;
    while let Some((val, depth, loc)) = stack.pop() {
        visited += 1;
        if visited > MAX_PREFLIGHT_VALUES {
            e.push(format!("$: exceeds {MAX_PREFLIGHT_VALUES} total values"));
            return e;
        }
        if !(val.is_array() || val.is_object()) {
            continue;
        }
        if depth >= MAX_NESTING_DEPTH {
            e.push(format!(
                "{loc}: exceeds nesting depth limit {MAX_NESTING_DEPTH}"
            ));
            return e;
        }
        match val {
            Value::Array(arr) => {
                let lim = if loc == "$" {
                    MAX_UNITS
                } else {
                    MAX_COLLECTION_ITEMS
                };
                if arr.len() > lim {
                    e.push(format!("{loc}: exceeds {lim} entries"));
                    return e;
                }
                stack.extend(
                    arr.iter()
                        .enumerate()
                        .rev()
                        .map(|(i, x)| (x, depth + 1, format!("{loc}[{i}]"))),
                );
            }
            Value::Object(map) => {
                if map.len() > MAX_OBJECT_FIELDS {
                    e.push(format!("{loc}: exceeds {MAX_OBJECT_FIELDS} object fields"));
                    return e;
                }
                stack.extend(
                    map.values()
                        .enumerate()
                        .rev()
                        .map(|(i, x)| (x, depth + 1, format!("{loc}{{{i}}}"))),
                );
            }
            _ => {}
        }
    }
    e
}

pub fn canonical_coverage_id(refs: &Value) -> Result<String, &'static str> {
    let map = refs.as_object().ok_or("canonical_refs must be an object")?;
    let mut fields = REF_FIELDS.to_vec();
    if map.contains_key("lifecycle") {
        fields.push("lifecycle");
    }
    if map.len() != fields.len() || fields.iter().any(|f| !map.contains_key(*f)) {
        return Err("canonical_refs has missing or unexpected fields");
    }
    let parts = fields
        .iter()
        .map(|f| {
            str_of(map, f)
                .ok_or("invalid canonical reference")
                .and_then(encode_canonical_ref)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(parts.join("::"))
}

fn validate_checks(obj: &Map<String, Value>, s: &mut Scope<'_>) {
    let loc = format!("{}.local_checks", s.base);
    let Some(arr) = arr_of(obj, "local_checks") else {
        s.err(".local_checks: expected array");
        return;
    };
    let lim = MAX_COLLECTION_ITEMS;
    if arr.len() > lim {
        s.err(format!(".local_checks: exceeds {lim} entries"));
    }
    for (i, item) in arr.iter().take(lim).enumerate() {
        let cb = format!("{loc}[{i}]");
        let mut cs = Scope::new(&cb, s.errs);
        let Some(chk) = item.as_object() else {
            cs.err(": expected object");
            continue;
        };
        cs.missing(chk, CHECK_FIELDS);
        let agent = chk.get("agent_id");
        if !is_safe_agent_id(agent) {
            cs.err(".agent_id: expected a canonical lowercase agent ID");
        }
        cs.str_arr(chk, "reviewed_paths", ArrayRule::NonEmptyPaths);
        cs.err_if(!is_text(chk.get("invariant")), ".invariant: invalid text");
        let method = str_of(chk, "method");
        let known = matches!(method, Some("source" | "local"));
        cs.err_if(!known, ".method: expected \"source\" or \"local\"");
        cs.err_if(!is_text(chk.get("result")), ".result: invalid text");
        let art = chk.get("artifact");
        let is_null = matches!(art, Some(Value::Null));
        match method {
            Some("source") => cs.err_if(!is_null, ".artifact: source-only check must use null"),
            Some("local") if !is_owned_artifact_path(art, agent) => {
                let id = str_of(chk, "agent_id").filter(|_| is_safe_agent_id(agent));
                let q = safe_quote_str(id.unwrap_or("<agent-id>"));
                let m = format!(".artifact: local check requires an artifact owned by agent {q}");
                cs.err(m);
            }
            _ if !known && !is_null && !is_safe_relative_path(art) => {
                cs.err(".artifact: expected null or a safe output-relative path");
            }
            _ => {}
        }
    }
}

fn unique_strs<'a>(iter: impl Iterator<Item = &'a str>) -> (Vec<&'a str>, HashSet<&'a str>) {
    let (mut list, mut set) = (Vec::new(), HashSet::new());
    for s in iter {
        if set.insert(s) {
            list.push(s);
        }
    }
    (list, set)
}

fn validate_path_ownership(unit: &Map<String, Value>, s: &mut Scope<'_>) {
    let (Some(rev), Some(chks)) = (arr_of(unit, "reviewed_paths"), arr_of(unit, "local_checks"))
    else {
        return;
    };
    let (agg_list, agg_set) = unique_strs(rev.iter().filter_map(Value::as_str));
    let (owned_list, owned_set) = unique_strs(
        chks.iter()
            .filter_map(|c| c.get("reviewed_paths")?.as_array())
            .flatten()
            .filter_map(Value::as_str),
    );
    for p in agg_list {
        if !owned_set.contains(p) {
            let q = safe_quote_str(p);
            s.err(format!(".reviewed_paths: {q} has no check owner"));
        }
    }
    for p in owned_list {
        if !agg_set.contains(p) {
            let q = safe_quote_str(p);
            let m =
                format!(".local_checks: owned path {q} is absent from aggregate reviewed_paths");
            s.err(m);
        }
    }
}

fn validate_excluded_blocks(unit: &Map<String, Value>, s: &mut Scope<'_>) {
    let loc = format!("{}.excluded_blocks", s.base);
    let Some(arr) = arr_of(unit, "excluded_blocks") else {
        s.err(".excluded_blocks: expected array");
        return;
    };
    let lim = MAX_COLLECTION_ITEMS;
    if arr.len() > lim {
        s.err(format!(".excluded_blocks: exceeds {lim} entries"));
    }
    let mut seen = HashSet::new();
    for (i, item) in arr.iter().take(MAX_COLLECTION_ITEMS).enumerate() {
        let eb = format!("{loc}[{i}]");
        let mut es = Scope::new(&eb, s.errs);
        let Some(entry) = item.as_object() else {
            es.err(": expected object");
            continue;
        };
        es.err_if(!is_text(entry.get("block")), ".block: invalid text");
        es.err_if(!is_text(entry.get("reason")), ".reason: invalid text");
        if let Some(blk) = str_of(entry, "block") {
            es.err_if(!seen.insert(blk), ".block: duplicate entry");
        }
    }
}

fn validate_evidence(obj: &Map<String, Value>, s: &mut Scope<'_>) {
    s.str_arr(obj, "reviewed_paths", ArrayRule::Paths);
    validate_checks(obj, s);
    validate_path_ownership(obj, s);
    s.str_arr(obj, "result_fingerprints", ArrayRule::Fingerprints);
    s.str_arr(obj, "unresolved", ArrayRule::Text);
}

fn semantic_tuple(u: &Map<String, Value>) -> Option<SemanticTuple> {
    let get = |k: &str| {
        str_of(u, k)
            .filter(|_| is_text(u.get(k)))
            .map(str::to_string)
    };
    let lc = if u.contains_key("lifecycle") {
        Some(get("lifecycle")?)
    } else {
        None
    };
    Some((
        get("surface")?,
        get("boundary")?,
        get("subsystem")?,
        get("attack_class")?,
        lc,
    ))
}

fn req_arr(u: &Map<String, Value>, field: &str, empty: bool, s: &mut Scope<'_>) {
    let non_empty = arr_of(u, field).is_some_and(|a| !a.is_empty());
    let qs = safe_quote_opt(u.get("status"));
    if empty && non_empty {
        let m = format!(".{field}: unit with status {qs} must keep this array empty");
        s.err(m);
    } else if !empty && !non_empty {
        s.err(format!(".{field}: unit with status {qs} requires entries"));
    }
}

fn validate_state_invariants(u: &Map<String, Value>, s: &mut Scope<'_>) {
    let status = str_of(u, "status");
    if status != Some("candidate") {
        req_arr(u, "result_fingerprints", true, s);
    }
    let unassigned = matches!(u.get("agent_id"), Some(Value::Null));
    let qs = safe_quote_opt(u.get("status"));
    match status {
        Some("planned") => {
            s.err_if(!unassigned, ".agent_id: planned unit must be unassigned");
            for f in ["reviewed_paths", "local_checks", "unresolved"] {
                req_arr(u, f, true, s);
            }
        }
        Some("not_applicable" | "out_of_scope" | "deferred") => {
            if !unassigned {
                s.err(format!(
                    ".agent_id: unit with status {qs} must be unassigned"
                ));
            }
            req_arr(u, "reviewed_paths", true, s);
            req_arr(u, "local_checks", true, s);
            req_arr(u, "unresolved", false, s);
        }
        Some("in_progress" | "blocked" | "covered" | "candidate") => {
            let msg =
                format!(".agent_id: unit with status {qs} requires a canonical lowercase agent ID");
            s.err_if(!is_safe_agent_id(u.get("agent_id")), &msg);
            let empty_ev = status == Some("in_progress");
            req_arr(u, "reviewed_paths", empty_ev, s);
            req_arr(u, "local_checks", empty_ev, s);
            match status {
                Some("in_progress" | "covered") => req_arr(u, "unresolved", true, s),
                Some("blocked") => req_arr(u, "unresolved", false, s),
                Some("candidate") => req_arr(u, "result_fingerprints", false, s),
                _ => {}
            }
        }
        _ => {}
    }
}

fn check_prior_reuse(
    obj: &Map<String, Value>,
    s: &mut Scope<'_>,
    owners: &HashSet<String>,
    arts: &mut HashSet<String>,
    record: bool,
) {
    let Some(arr) = arr_of(obj, "local_checks") else {
        return;
    };
    let q = if record { "earlier" } else { "archived" };
    for (i, chk) in arr.iter().enumerate() {
        let Some(chk) = chk.as_object() else {
            continue;
        };
        if str_of(chk, "agent_id").is_some_and(|id| owners.contains(id)) {
            let msg = format!("prior assignment owner evidence must remain in its {q} attempt");
            s.err(format!(".local_checks[{i}].agent_id: {msg}"));
        }
        if let Some(art) = str_of(chk, "artifact") {
            if arts.contains(art) {
                let m = format!(
                    ".local_checks[{i}].artifact: artifact from an {q} attempt cannot be reused"
                );
                s.err(m);
            }
            if record && str_of(chk, "method") == Some("local") {
                arts.insert(art.into());
            }
        }
    }
}

fn validate_attempts(unit: &Map<String, Value>, s: &mut Scope<'_>) {
    let Some(arr) = arr_of(unit, "attempts") else {
        s.err(".attempts: expected array");
        return;
    };
    let lim = MAX_COLLECTION_ITEMS;
    if arr.len() > lim {
        s.err(format!(".attempts: exceeds {lim} entries"));
    }
    let (mut owners, mut arts, mut prev_wave) = (HashSet::new(), HashSet::new(), 0.0_f64);
    let unit_wave = json_integer_f64(unit.get("wave"));
    for (i, item) in arr.iter().take(lim).enumerate() {
        let ab = format!("{}.attempts[{i}]", s.base);
        let mut a = Scope::new(&ab, s.errs);
        let Some(att) = item.as_object() else {
            a.err(": expected object");
            continue;
        };
        a.missing(att, ATTEMPT_FIELDS);
        match json_integer_f64(att.get("wave")) {
            Some(w) if w >= 1.0 => {
                if w <= prev_wave {
                    a.err(".wave: archived attempt waves must be strictly increasing");
                }
                if unit_wave.is_some_and(|uw| w >= uw) {
                    let qw = safe_quote_opt(unit.get("wave"));
                    let m = format!(".wave: archived attempt wave must precede current wave {qw}");
                    a.err(m);
                }
                prev_wave = w;
            }
            _ => a.err(".wave: expected a positive integer"),
        }
        if !matches!(
            str_of(att, "status"),
            Some("covered" | "candidate" | "blocked")
        ) {
            a.err(".status: expected \"covered\", \"candidate\", or \"blocked\"");
        }
        let mut fresh = None;
        if !is_safe_agent_id(att.get("agent_id")) {
            a.err(".agent_id: archived attempt requires a canonical lowercase agent ID");
        } else if let Some(id) = str_of(att, "agent_id") {
            if owners.contains(id) {
                a.err(".agent_id: assignment owner must be fresh for each attempt");
            } else {
                fresh = Some(id.to_string());
            }
        }
        validate_evidence(att, &mut a);
        if !is_text(att.get("reassignment_reason")) {
            a.err(".reassignment_reason: invalid text");
        }
        validate_state_invariants(att, &mut a);
        check_prior_reuse(att, &mut a, &owners, &mut arts, true);
        if let Some(id) = fresh {
            owners.insert(id);
        }
    }
    if is_safe_agent_id(unit.get("agent_id"))
        && str_of(unit, "agent_id").is_some_and(|id| owners.contains(id))
    {
        s.err(".agent_id: current assignment owner must be fresh after reassignment");
    }
    check_prior_reuse(unit, s, &owners, &mut arts, false);
}

fn collect_unit_errors(unit_val: &Value, index: usize) -> Vec<String> {
    let mut e = ErrorList::default();
    let b = format!("$[{index}]");
    let mut s = Scope::new(&b, &mut e);
    let Some(unit) = unit_val.as_object() else {
        s.err(": expected object");
        return e.into_vec();
    };
    s.missing(unit, REQUIRED_FIELDS);
    for f in REF_FIELDS {
        s.err_if(!is_text(unit.get(f)), &format!(".{f}: invalid text"));
    }
    if unit.contains_key("lifecycle") {
        s.err_if(!is_text(unit.get("lifecycle")), ".lifecycle: invalid text");
    }
    let mut expected_id = None;
    match unit.get("canonical_refs").and_then(Value::as_object) {
        None => s.err(".canonical_refs: expected object"),
        Some(refs) => {
            let mut expected = REF_FIELDS.to_vec();
            if refs.contains_key("lifecycle") {
                expected.push("lifecycle");
            }
            let rloc = format!("{b}.canonical_refs");
            let mut rs = Scope::new(&rloc, s.errs);
            for f in &expected {
                if !refs.contains_key(*f) {
                    rs.err(format!(": missing required field {}", safe_quote_str(f)));
                } else if !is_canonical_ref(refs.get(*f)) {
                    rs.err(format!(".{f}: invalid canonical reference"));
                }
            }
            if refs.keys().any(|k| !expected.contains(&k.as_str())) {
                rs.err(": contains unexpected fields");
            }
            if unit.contains_key("lifecycle") != refs.contains_key("lifecycle") {
                s.err(": lifecycle and canonical_refs.lifecycle must appear together");
            }
            expected_id = unit
                .get("canonical_refs")
                .and_then(|v| canonical_coverage_id(v).ok());
        }
    }
    if !is_visible_text(unit.get("coverage_id"), MAX_COVERAGE_ID_LENGTH) {
        s.err(".coverage_id: invalid text");
    } else if let (Some(exp), Some(act)) = (expected_id.as_deref(), str_of(unit, "coverage_id"))
        && act != exp
    {
        let q = safe_quote_str(exp);
        s.err(format!(".coverage_id: expected canonical ID {q}"));
    }
    s.str_arr(unit, "starting_paths", ArrayRule::NonEmptyPaths);
    let ord = unit.get("ordinary_attack_class_block");
    if !matches!(ord, Some(Value::Null)) && !is_text(ord) {
        s.err(".ordinary_attack_class_block: expected null or non-empty text");
    }
    s.str_arr(unit, "selected_companion_blocks", ArrayRule::Text);
    validate_excluded_blocks(unit, &mut s);
    if let (Some(sel), Some(excl)) = (
        arr_of(unit, "selected_companion_blocks"),
        arr_of(unit, "excluded_blocks"),
    ) {
        for (bi, entry) in excl.iter().enumerate() {
            if let Some(block) = entry.as_object().and_then(|o| o.get("block"))
                && sel.iter().any(|x| deep_equal(x, block))
            {
                s.err(format!(
                    ".excluded_blocks[{bi}].block: block is also selected"
                ));
            }
        }
    }
    if !str_of(unit, "prior_status").is_some_and(|v| PRIOR_STATUSES.split(' ').any(|x| x == v)) {
        let q = safe_quote_opt(unit.get("prior_status"));
        s.err(format!(".prior_status: invalid value {q}"));
    }
    if !str_of(unit, "status").is_some_and(|v| STATUSES.split(' ').any(|x| x == v)) {
        let q = safe_quote_opt(unit.get("status"));
        s.err(format!(".status: invalid value {q}"));
    }
    if !json_integer_f64(unit.get("wave")).is_some_and(|w| w >= 1.0) {
        s.err(".wave: expected a positive integer");
    }
    if !matches!(unit.get("agent_id"), Some(Value::Null)) && !is_safe_agent_id(unit.get("agent_id"))
    {
        s.err(".agent_id: expected null or a safe agent ID");
    }
    validate_attempts(unit, &mut s);
    validate_evidence(unit, &mut s);
    validate_state_invariants(unit, &mut s);
    e.into_vec()
}

pub fn validate_document(ledger: &Value) -> Vec<String> {
    let mut e = ErrorList::default();
    let Some(units) = ledger.as_array() else {
        e.push("$: expected a top-level array");
        return e.into_vec();
    };
    if units.len() > MAX_UNITS {
        e.push(format!("$: exceeds {MAX_UNITS} coverage units"));
        return e.into_vec();
    }
    let pre = preflight_document(ledger).into_vec();
    if !pre.is_empty() {
        return pre;
    }
    let mut ids: HashMap<String, (usize, Option<SemanticTuple>)> = HashMap::new();
    let mut semantics: HashMap<SemanticTuple, (String, usize)> = HashMap::new();
    let mut prev_id: Option<String> = None;
    for (i, unit) in units.iter().enumerate() {
        if e.is_full() {
            break;
        }
        e.extend(collect_unit_errors(unit, i));
        if e.is_full() {
            break;
        }
        let Some((map, cid)) = unit
            .as_object()
            .and_then(|m| Some((m, str_of(m, "coverage_id")?)))
        else {
            continue;
        };
        let key = semantic_tuple(map);
        if let Some((pi, pk)) = ids.get(cid) {
            let qual = if key.is_some() && pk.is_some() && pk != &key {
                "canonical identity collision with different semantic fields"
            } else {
                "duplicate coverage ID"
            };
            e.push(format!("$[{i}].coverage_id: {qual} at $[{pi}]"));
        } else {
            ids.insert(cid.into(), (i, key.clone()));
        }
        if let Some(tuple) = key {
            if let Some((pid, pi)) = semantics.get(&tuple)
                && pid != cid
            {
                let q = safe_quote_str(pid);
                let msg = format!("semantic tuple already uses coverage ID {q} at $[{pi}]");
                e.push(format!("$[{i}].canonical_refs: {msg}"));
            } else {
                semantics.insert(tuple, (cid.into(), i));
            }
        }
        if prev_id
            .as_deref()
            .is_some_and(|p| cmp_utf16(p, cid) == Ordering::Greater)
        {
            e.push(format!(
                "$[{i}].coverage_id: units must be sorted lexicographically"
            ));
        }
        prev_id = Some(cid.into());
    }
    e.into_vec()
}

pub fn run_coverage_ledger(file: &Path, stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let contents = match read_file_within_limit(file) {
        Ok(text) => text,
        Err(reason) => {
            let _ = writeln!(stderr, "Failed to read coverage ledger: {reason}");
            return 1;
        }
    };
    let ledger: Value = match preflight_json_text(&contents)
        .and_then(|()| serde_json::from_str(&contents).map_err(|_| "invalid JSON syntax".into()))
    {
        Ok(val) => val,
        Err(reason) => {
            let _ = writeln!(stderr, "Failed to parse coverage ledger: {reason}");
            return 1;
        }
    };
    let errs = validate_document(&ledger);
    for msg in &errs {
        let _ = writeln!(stderr, "ERROR: {msg}");
    }
    if !errs.is_empty() {
        let cap = if errs.len() == MAX_VALIDATION_ERRORS {
            format!("; output capped at {MAX_VALIDATION_ERRORS}")
        } else {
            String::new()
        };
        let _ = writeln!(stderr, "FAIL: {} validation error(s){cap}", errs.len());
        return 1;
    }
    let count = ledger.as_array().map_or(0, Vec::len);
    let _ = writeln!(stdout, "PASS: {count} coverage units valid");
    0
}
