use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use http::Method;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use crate::fake_cli::{
    AfInvocationRecord, GhInvocationRecord, InvocationRecord, atomic_write_bytes,
    update_af_board_state,
};
use crate::local_sites::LocalSitesHarness;
use crate::sandbox::{OutOfProcessSandbox, RunnerPaths, SANDBOX_TOKEN, SandboxLaunchConfig};
use crate::schema::LocalSiteKind::{self, LocalFakeBlog, LocalFakeEditor, LocalResearchFixtures};
use crate::schema::{
    AfRecordingAssert, FakeControl, FakeProviderSpec, FileAssert, GhRecordingAssert, JourneySpec,
    JourneyTier, NoInvocationsAssert, RecordingAssert, SUPPORTED_PROVIDERS, SiteAssert, StepSpec,
    StepTier, actor_mobile_scope, step_leaves_unsettled_async,
    validate_no_invocations_step_pairing,
};
use crate::ws_db::{CheckError, WsClientPool, check_db_assert_classified};

const ALL_SITES: [LocalSiteKind; 3] = [LocalFakeBlog, LocalFakeEditor, LocalResearchFixtures];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JourneyError {
    Assertion {
        step_id: String,
        is_last_step: bool,
        message: String,
    },
    Precondition {
        step_id: String,
        is_last_step: bool,
        message: String,
    },
    Harness(String),
}

impl JourneyError {
    pub fn into_message(self) -> String {
        match self {
            Self::Assertion { message, .. }
            | Self::Precondition { message, .. }
            | Self::Harness(message) => message,
        }
    }
}

impl fmt::Display for JourneyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Assertion { message, .. }
            | Self::Precondition { message, .. }
            | Self::Harness(message) => f.write_str(message),
        }
    }
}

fn step_has_downstream_assertions(step: &StepSpec) -> bool {
    let api_checks = step.api.as_ref().is_some_and(|a| {
        a.wait_terminal.is_some()
            || !a.expect_json.is_empty()
            || !a.expect_json_contains.is_empty()
            || !a.expect_json_not_contains.is_empty()
            || !a.expect_json_absent.is_empty()
            || !a.expect_response_not_contains.is_empty()
            || !a.expect_array_any.is_empty()
            || !a.expect_array_none.is_empty()
    });
    api_checks
        || !step.ws_assert.is_empty()
        || step.fake_assert.is_some()
        || step.profile_assert.is_some()
        || !step.db_assert.is_empty()
        || step.site_assert.is_some()
        || !step.file_assert.is_empty()
}

fn is_precondition_status_mismatch(
    step: &StepSpec,
    actual_status: u16,
    expected_status: u16,
) -> bool {
    if matches!(actual_status, 401 | 404 | 405 | 500..=599) {
        return true;
    }
    (200..300).contains(&expected_status) && step_has_downstream_assertions(step)
}

fn classify_api_status_mismatch(
    step: &StepSpec,
    is_last_step: bool,
    actual_status: u16,
    expected_status: u16,
    resp: &Value,
) -> JourneyError {
    let message = format!(
        "{}: status {actual_status} != {expected_status} ({resp})",
        step.id
    );
    if is_precondition_status_mismatch(step, actual_status, expected_status) {
        JourneyError::Precondition {
            step_id: step.id.clone(),
            is_last_step,
            message,
        }
    } else {
        JourneyError::Assertion {
            step_id: step.id.clone(),
            is_last_step,
            message,
        }
    }
}

fn map_check(step_id: &str, is_last_step: bool, err: CheckError) -> JourneyError {
    match err {
        CheckError::Assertion(message) => JourneyError::Assertion {
            step_id: step_id.to_string(),
            is_last_step,
            message,
        },
        CheckError::Harness(message) => JourneyError::Harness(message),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectFailOutcome {
    StillRed {
        journey_id: String,
        path: PathBuf,
        reason: String,
    },
    UnexpectedPass {
        journey_id: String,
        path: PathBuf,
    },
    HarnessError {
        journey_id: String,
        path: PathBuf,
        error: String,
    },
}

impl ExpectFailOutcome {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::StillRed { .. } => 0,
            Self::UnexpectedPass { .. } => 1,
            Self::HarnessError { .. } => 2,
        }
    }

    pub fn format_message(&self) -> String {
        match self {
            Self::StillRed {
                journey_id,
                path,
                reason,
            } => format!(
                "{reason}\nstill red (expected): {journey_id} ({})",
                path.display()
            ),
            Self::UnexpectedPass { journey_id, path } => format!(
                "unexpected pass: {journey_id} ({}) passed under --expect-fail; move {} to tests/journeys/regression/",
                path.display(),
                path.display()
            ),
            Self::HarnessError {
                journey_id,
                path,
                error,
            } => format!("harness error: {journey_id} ({}): {error}", path.display()),
        }
    }
}

pub fn evaluate_expect_fail(
    journey_id: &str,
    path: &Path,
    result: Result<JourneyRunReport, JourneyError>,
) -> ExpectFailOutcome {
    match result {
        Err(JourneyError::Assertion {
            is_last_step: true,
            message,
            ..
        }) => ExpectFailOutcome::StillRed {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
            reason: message,
        },
        Err(JourneyError::Assertion {
            step_id,
            is_last_step: false,
            message,
        }) => ExpectFailOutcome::HarnessError {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
            error: format!(
                "prerequisite step '{step_id}' failed before final assertion: {message}"
            ),
        },
        Ok(report) if report.steps_executed == 0 => ExpectFailOutcome::HarnessError {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
            error: "journey executed 0 steps".to_string(),
        },
        Ok(_) => ExpectFailOutcome::UnexpectedPass {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
        },
        Err(JourneyError::Precondition {
            step_id,
            is_last_step: false,
            message,
        }) => ExpectFailOutcome::HarnessError {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
            error: format!(
                "prerequisite step '{step_id}' failed before final assertion: {message}"
            ),
        },
        Err(JourneyError::Precondition {
            step_id,
            is_last_step: true,
            message,
        }) => ExpectFailOutcome::HarnessError {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
            error: format!("precondition failed in final step '{step_id}': {message}"),
        },
        Err(JourneyError::Harness(error)) => ExpectFailOutcome::HarnessError {
            journey_id: journey_id.to_string(),
            path: path.to_path_buf(),
            error,
        },
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyRunReport {
    pub id: String,
    pub steps_executed: usize,
    pub invocations: usize,
}

const RUNNER_VAR_PREFIXES: [&str; 8] = [
    "$VAR_",
    "$REPO_",
    "$SKILL_",
    "$SITE_",
    "$DATA_",
    "$WS_",
    "$SANDBOX_",
    "$CANON_",
];

fn find_unresolved_var(text: &str) -> Option<String> {
    let mut i = 0;
    while let Some(rel) = text[i..].find('$') {
        let pos = i + rel;
        let rest = &text[pos..];
        for prefix in RUNNER_VAR_PREFIXES {
            if let Some(after) = rest.strip_prefix(prefix) {
                let len = after
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
                if len > 0 {
                    return Some(rest[..prefix.len() + len].to_string());
                }
            }
        }
        i = pos + 1;
        if i >= text.len() {
            break;
        }
    }
    None
}

fn find_unresolved_var_in_val(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => find_unresolved_var(s),
        Value::Array(arr) => arr.iter().find_map(find_unresolved_var_in_val),
        Value::Object(map) => map.values().find_map(find_unresolved_var_in_val),
        _ => None,
    }
}

fn subst_str(raw: &str, vars: &BTreeMap<String, String>) -> String {
    let mut keys: Vec<&String> = vars.keys().collect();
    keys.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let mut out = raw.to_string();
    for k in keys {
        out = out.replace(&format!("${k}"), &vars[k]);
    }
    out
}

fn subst_str_checked(
    step_id: &str,
    raw: &str,
    vars: &BTreeMap<String, String>,
) -> Result<String, CheckError> {
    let out = subst_str(raw, vars);
    if let Some(var) = find_unresolved_var(&out) {
        return Err(CheckError::Harness(format!(
            "{step_id}: unresolved variable '{var}'"
        )));
    }
    Ok(out)
}

fn subst_val(
    val: &Value,
    vars: &BTreeMap<String, String>,
    jvars: &BTreeMap<String, Value>,
) -> Value {
    match val {
        Value::String(s) => {
            if let Some(key) = s.strip_prefix('$')
                && !key.contains('$')
                && let Some(jv) = jvars.get(key)
                && !jv.is_string()
                && !jv.is_null()
            {
                return jv.clone();
            }
            Value::String(subst_str(s, vars))
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| subst_val(v, vars, jvars)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), subst_val(v, vars, jvars)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn subst_val_checked(
    step_id: &str,
    val: &Value,
    vars: &BTreeMap<String, String>,
    jvars: &BTreeMap<String, Value>,
) -> Result<Value, CheckError> {
    let out = subst_val(val, vars, jvars);
    if let Some(var) = find_unresolved_var_in_val(&out) {
        return Err(CheckError::Harness(format!(
            "{step_id}: unresolved variable '{var}'"
        )));
    }
    Ok(out)
}

fn check_recording(
    step: &str,
    recs: &[InvocationRecord],
    e: &RecordingAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), CheckError> {
    let r = match e.invocation_order {
        Some(o) => recs
            .iter()
            .find(|r| r.seq == o)
            .ok_or_else(|| CheckError::Assertion(format!("{step}: seq {o}")))?,
        None => recs
            .last()
            .ok_or_else(|| CheckError::Assertion(format!("{step}: no invocations")))?,
    };
    let resolved_provider = e
        .provider
        .as_deref()
        .map(|v| subst_str_checked(step, v, vars))
        .transpose()?;
    let resolved_model = e
        .model
        .as_deref()
        .map(|v| subst_str_checked(step, v, vars))
        .transpose()?;
    let resolved_effort = e
        .effort
        .as_deref()
        .map(|v| subst_str_checked(step, v, vars))
        .transpose()?;
    for (k, w, g) in [
        (
            "provider",
            resolved_provider.as_deref(),
            Some(r.provider.as_str()),
        ),
        ("model", resolved_model.as_deref(), r.model.as_deref()),
        ("effort", resolved_effort.as_deref(), r.effort.as_deref()),
    ] {
        if w.is_some_and(|x| g != Some(x)) {
            return Err(CheckError::Assertion(format!("{step}: {k} {w:?} != {g:?}")));
        }
    }
    let acct = r.account_env_key.as_deref().unwrap_or("");
    if e.account_env_key_prefix
        .as_deref()
        .is_some_and(|p| !acct.starts_with(p))
    {
        return Err(CheckError::Assertion(format!(
            "{step}: accountEnvKey '{acct}'"
        )));
    }
    let instr = r.instructions_text.as_deref().unwrap_or("");
    for (lbl, hay, ns, want) in [
        ("instructions", instr, &e.instructions_contains, true),
        ("instructions", instr, &e.instructions_not_contains, false),
        ("prompt", &r.prompt_text, &e.prompt_contains, true),
        ("prompt", &r.prompt_text, &e.prompt_not_contains, false),
    ] {
        for n in ns {
            let needle = subst_str_checked(step, n, vars)?;
            if hay.contains(&needle) != want {
                return Err(CheckError::Assertion(format!(
                    "{step}: {lbl} '{needle}' (want={want})"
                )));
            }
        }
    }
    if e.resume_token_present
        .is_some_and(|w| r.resume_token.is_some() != w)
    {
        return Err(CheckError::Assertion(format!(
            "{step}: resumeToken {:?}",
            r.resume_token
        )));
    }
    let has_any = |hs: &[String], needle: &str| hs.iter().any(|x| x.contains(needle));
    for f in &e.sandbox_flags_contains {
        let exp = subst_str_checked(step, f, vars)?;
        if !has_any(&r.sandbox_flags, &exp) {
            return Err(CheckError::Assertion(format!(
                "{step}: missing flag '{exp}'"
            )));
        }
    }
    for f in &e.sandbox_flags_not_contains {
        let bad = subst_str_checked(step, f, vars)?;
        if has_any(&r.sandbox_flags, &bad) {
            return Err(CheckError::Assertion(format!(
                "{step}: forbidden flag '{bad}'"
            )));
        }
    }
    if let Some(want) = e.bypass_present
        && r.bypass_flags.is_empty() == want
    {
        return Err(CheckError::Assertion(format!(
            "{step}: bypassFlags {:?} (want present={want})",
            r.bypass_flags
        )));
    }
    for f in &e.bypass_flags_contains {
        let exp = subst_str_checked(step, f, vars)?;
        if !has_any(&r.bypass_flags, &exp) {
            return Err(CheckError::Assertion(format!(
                "{step}: missing bypass flag '{exp}' in {:?}",
                r.bypass_flags
            )));
        }
    }
    for f in &e.bypass_flags_not_contains {
        let bad = subst_str_checked(step, f, vars)?;
        if has_any(&r.bypass_flags, &bad) {
            return Err(CheckError::Assertion(format!(
                "{step}: forbidden bypass flag '{bad}' in {:?}",
                r.bypass_flags
            )));
        }
    }
    for d in &e.readable_dirs_contains {
        let exp = subst_str_checked(step, d, vars)?;
        if !has_any(&r.readable_dirs, &exp) {
            return Err(CheckError::Assertion(format!(
                "{step}: missing dir '{exp}'"
            )));
        }
    }
    let cwd = r.cwd.as_deref().unwrap_or("");
    for needle in &e.cwd_contains {
        let exp = subst_str_checked(step, needle, vars)?;
        if !cwd.contains(&exp) {
            return Err(CheckError::Assertion(format!(
                "{step}: cwd '{cwd}' missing '{exp}'"
            )));
        }
    }
    for needle in &e.cwd_not_contains {
        let bad = subst_str_checked(step, needle, vars)?;
        if cwd.contains(&bad) {
            return Err(CheckError::Assertion(format!(
                "{step}: cwd '{cwd}' contained forbidden '{bad}'"
            )));
        }
    }
    for tool in &e.mcp_calls_contains {
        let exp = subst_str_checked(step, tool, vars)?;
        if !r.mcp_calls.iter().any(|c| c == &exp) {
            return Err(CheckError::Assertion(format!(
                "{step}: missing mcp call '{exp}' in {:?}",
                r.mcp_calls
            )));
        }
    }
    Ok(())
}

fn check_no_invocations(
    step: &str,
    recs: &[InvocationRecord],
    e: &NoInvocationsAssert,
) -> Result<(), String> {
    match e.provider.as_deref() {
        Some(prov) => {
            let matched = recs.iter().filter(|r| r.provider == prov).count();
            if matched > 0 {
                return Err(format!(
                    "{step}: expected 0 invocations for provider '{prov}', got {matched}"
                ));
            }
        }
        None => {
            if !recs.is_empty() {
                let providers: Vec<&str> = recs.iter().map(|r| r.provider.as_str()).collect();
                return Err(format!(
                    "{step}: expected 0 provider invocations, got {} ({})",
                    recs.len(),
                    providers.join(", ")
                ));
            }
        }
    }
    Ok(())
}

fn check_af_recording(
    step: &str,
    recs: &[AfInvocationRecord],
    e: &AfRecordingAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), CheckError> {
    if let Some(absent) = &e.absent_command {
        if recs.iter().any(|rec| rec.command == *absent) {
            return Err(CheckError::Assertion(format!(
                "{step}: unexpected af command '{absent}'"
            )));
        }
        if e.invocation_order.is_none()
            && e.command.is_none()
            && e.composition.is_none()
            && e.provider.is_none()
            && e.model.is_none()
            && e.effort.is_none()
            && e.argv_contains.is_empty()
            && e.count.is_none()
        {
            return Ok(());
        }
    }
    if let Some(expected_count) = e.count {
        let matched = recs
            .iter()
            .filter(|rec| e.command.as_deref().is_none_or(|c| rec.command == c))
            .count();
        if matched != expected_count {
            return Err(CheckError::Assertion(format!(
                "{step}: af count {matched} != {expected_count} (cmd={:?})",
                e.command
            )));
        }
        if e.invocation_order.is_none()
            && e.composition.is_none()
            && e.provider.is_none()
            && e.model.is_none()
            && e.effort.is_none()
            && e.argv_contains.is_empty()
        {
            return Ok(());
        }
    }
    let r = match e.invocation_order {
        Some(o) => recs
            .iter()
            .find(|r| r.seq == o)
            .ok_or_else(|| CheckError::Assertion(format!("{step}: af seq {o}")))?,
        None => recs
            .last()
            .ok_or_else(|| CheckError::Assertion(format!("{step}: no af invocations")))?,
    };
    for (k, w, g) in [
        ("command", e.command.as_deref(), Some(r.command.as_str())),
        (
            "composition",
            e.composition.as_deref(),
            r.composition.as_deref(),
        ),
        ("provider", e.provider.as_deref(), r.provider.as_deref()),
        ("model", e.model.as_deref(), r.model.as_deref()),
        ("effort", e.effort.as_deref(), r.effort.as_deref()),
    ] {
        if let Some(raw) = w {
            let exp = subst_str_checked(step, raw, vars)?;
            if g != Some(exp.as_str()) {
                return Err(CheckError::Assertion(format!(
                    "{step}: af {k} '{exp}' != {g:?}"
                )));
            }
        }
    }
    for needle in &e.argv_contains {
        let exp = subst_str_checked(step, needle, vars)?;
        if !r.argv.iter().any(|a| a.contains(&exp)) {
            return Err(CheckError::Assertion(format!(
                "{step}: af argv missing '{exp}' in {:?}",
                r.argv
            )));
        }
    }
    Ok(())
}

fn check_gh_recording(
    step: &str,
    recs: &[GhInvocationRecord],
    e: &GhRecordingAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), CheckError> {
    if let Some(absent) = &e.absent_command {
        if recs.iter().any(|rec| rec.command == *absent) {
            return Err(CheckError::Assertion(format!(
                "{step}: unexpected gh command '{absent}'"
            )));
        }
        if e.invocation_order.is_none()
            && e.command.is_none()
            && e.argv_contains.is_empty()
            && e.count.is_none()
        {
            return Ok(());
        }
    }
    if let Some(expected_count) = e.count {
        let matched = recs
            .iter()
            .filter(|rec| e.command.as_deref().is_none_or(|c| rec.command == c))
            .count();
        if matched != expected_count {
            return Err(CheckError::Assertion(format!(
                "{step}: gh count {matched} != {expected_count} (cmd={:?})",
                e.command
            )));
        }
        if e.invocation_order.is_none() && e.argv_contains.is_empty() {
            return Ok(());
        }
    }
    let r = match e.invocation_order {
        Some(o) => recs
            .iter()
            .find(|r| r.seq == o)
            .ok_or_else(|| CheckError::Assertion(format!("{step}: gh seq {o}")))?,
        None => recs
            .last()
            .ok_or_else(|| CheckError::Assertion(format!("{step}: no gh invocations")))?,
    };
    if let Some(cmd) = e.command.as_deref()
        && r.command != cmd
    {
        return Err(CheckError::Assertion(format!(
            "{step}: gh command '{cmd}' != '{}'",
            r.command
        )));
    }
    for needle in &e.argv_contains {
        let exp = subst_str_checked(step, needle, vars)?;
        if !r.argv.iter().any(|a| a.contains(&exp)) {
            return Err(CheckError::Assertion(format!(
                "{step}: gh argv missing '{exp}' in {:?}",
                r.argv
            )));
        }
    }
    Ok(())
}

fn item_matches(el: &Value, matcher: &Value) -> bool {
    let Some(obj) = matcher.as_object() else {
        return el == matcher;
    };
    obj.iter().all(|(k, want)| {
        let got = if k.starts_with('/') {
            el.pointer(k)
        } else {
            el.get(k)
        };
        got.is_some_and(|g| item_matches(g, want))
    })
}

fn check_api_assertions(
    step_id: &str,
    api: &crate::schema::ApiStep,
    resp: &Value,
    vars: &BTreeMap<String, String>,
    jvars: &BTreeMap<String, Value>,
) -> Result<(), CheckError> {
    for (ptr, want) in &api.expect_json {
        let got = resp.pointer(ptr).cloned().unwrap_or(Value::Null);
        let expected = subst_val_checked(step_id, want, vars, jvars)?;
        if got != expected {
            return Err(CheckError::Assertion(format!(
                "{step_id}: json '{ptr}' got {got}"
            )));
        }
    }
    let text_at = |ptr: &str| -> Result<String, CheckError> {
        let val = if ptr.is_empty() {
            Some(resp)
        } else {
            resp.pointer(ptr)
        };
        match val {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(v) => Ok(v.to_string()),
            None => Err(CheckError::Assertion(format!(
                "{step_id}: missing pointer '{ptr}' in {resp}"
            ))),
        }
    };
    for (ptr, needles) in &api.expect_json_contains {
        let hay = text_at(ptr)?;
        for n in needles {
            let exp = subst_str_checked(step_id, n, vars)?;
            if !hay.contains(&exp) {
                return Err(CheckError::Assertion(format!(
                    "{step_id}: '{ptr}' missing '{exp}' in '{hay}'"
                )));
            }
        }
    }
    for (ptr, needles) in &api.expect_json_not_contains {
        let hay = text_at(ptr)?;
        for n in needles {
            let bad = subst_str_checked(step_id, n, vars)?;
            if hay.contains(&bad) {
                return Err(CheckError::Assertion(format!(
                    "{step_id}: '{ptr}' unexpectedly contained '{bad}'"
                )));
            }
        }
    }
    for ptr in &api.expect_json_absent {
        if resp.pointer(ptr).is_some_and(|v| !v.is_null()) {
            return Err(CheckError::Assertion(format!(
                "{step_id}: expected '{ptr}' absent"
            )));
        }
    }
    if !api.expect_response_not_contains.is_empty() {
        let raw = resp.to_string();
        for n in &api.expect_response_not_contains {
            let bad = subst_str_checked(step_id, n, vars)?;
            if raw.contains(&bad) {
                return Err(CheckError::Assertion(format!(
                    "{step_id}: response contained forbidden '{bad}'"
                )));
            }
        }
    }
    for (ptr, matcher) in &api.expect_array_any {
        let arr = if ptr.is_empty() {
            resp.as_array()
        } else {
            resp.pointer(ptr).and_then(Value::as_array)
        }
        .ok_or_else(|| CheckError::Assertion(format!("{step_id}: '{ptr}' is not an array")))?;
        let m = subst_val_checked(step_id, matcher, vars, jvars)?;
        if !arr.iter().any(|el| item_matches(el, &m)) {
            return Err(CheckError::Assertion(format!(
                "{step_id}: '{ptr}' has no element matching {m} in {}",
                Value::Array(arr.clone())
            )));
        }
    }
    for (ptr, matcher) in &api.expect_array_none {
        let arr = if ptr.is_empty() {
            resp.as_array()
        } else {
            resp.pointer(ptr).and_then(Value::as_array)
        }
        .ok_or_else(|| CheckError::Assertion(format!("{step_id}: '{ptr}' is not an array")))?;
        let m = subst_val_checked(step_id, matcher, vars, jvars)?;
        if arr.iter().any(|el| item_matches(el, &m)) {
            return Err(CheckError::Assertion(format!(
                "{step_id}: '{ptr}' matched forbidden element {m}"
            )));
        }
    }
    Ok(())
}

fn apply_fake_control(
    step_id: &str,
    sb: &OutOfProcessSandbox,
    fc: &FakeControl,
    vars: &mut BTreeMap<String, String>,
    jvars: &BTreeMap<String, Value>,
) -> Result<(), String> {
    let fake_dir = sb.path("fake");
    if let Some(rules) = &fc.update_script {
        let val = subst_val_checked(
            step_id,
            &serde_json::to_value(rules).map_err(|e| e.to_string())?,
            vars,
            jvars,
        )
        .map_err(CheckError::into_message)?;
        let bytes = serde_json::to_vec(&val).map_err(|e| e.to_string())?;
        atomic_write_bytes(&fake_dir.join("fake-script.json"), &bytes)?;
    }
    if let Some(issues) = &fc.gh_issues {
        let val = subst_val_checked(
            step_id,
            &serde_json::to_value(issues).map_err(|e| e.to_string())?,
            vars,
            jvars,
        )
        .map_err(CheckError::into_message)?;
        let bytes = serde_json::to_vec(&val).map_err(|e| e.to_string())?;
        atomic_write_bytes(&fake_dir.join("gh-issues.json"), &bytes)?;
    }
    if let Some(prs) = &fc.gh_prs {
        let val = subst_val_checked(
            step_id,
            &serde_json::to_value(prs).map_err(|e| e.to_string())?,
            vars,
            jvars,
        )
        .map_err(CheckError::into_message)?;
        let bytes = serde_json::to_vec(&val).map_err(|e| e.to_string())?;
        atomic_write_bytes(&fake_dir.join("gh-prs.json"), &bytes)?;
    }
    let committed_sha = if let Some(tgc) = &fc.touch_git_commit {
        let sha = sb.commit_repo_file(&tgc.repo, &tgc.rel_path, &tgc.content)?;
        vars.insert("VAR_HEAD_SHA".into(), sha.clone());
        Some(sha)
    } else {
        None
    };
    if let Some(trf) = &fc.touch_repo_file {
        sb.write_repo_file(&trf.repo, &trf.rel_path, &trf.content)?;
    }
    if committed_sha.is_some()
        || fc.af_board_mode.is_some()
        || fc.af_cost_usd.is_some()
        || fc.af_cost_unknown.is_some()
    {
        update_af_board_state(&fake_dir, |board| {
            if let Some(sha) = &committed_sha {
                board.done_sha = Some(sha.clone());
            }
            if let Some(mode) = &fc.af_board_mode {
                board.mode = mode.clone();
            }
            if let Some(usd) = fc.af_cost_usd {
                board.cost_usd = Some(usd);
            }
            if let Some(unknown) = fc.af_cost_unknown {
                board.cost_unknown = unknown;
            }
        })?;
    }
    Ok(())
}

fn parse_ws_from_seq(
    step_id: &str,
    from_seq: Option<&Value>,
    vars: &BTreeMap<String, String>,
    jvars: &BTreeMap<String, Value>,
) -> Result<Option<i64>, String> {
    let Some(raw) = from_seq else {
        return Ok(None);
    };
    let val = subst_val_checked(step_id, raw, vars, jvars).map_err(CheckError::into_message)?;
    let seq = val
        .as_i64()
        .or_else(|| val.as_str().and_then(|s| s.parse::<i64>().ok()))
        .ok_or_else(|| format!("{step_id}: invalid wsAction.fromSeq {val}"))?;
    Ok(Some(seq))
}

fn extract_project_id_from_path(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/api/projects/")?;
    let pid = rest.split(['/', '?']).next()?;
    if pid.is_empty() { None } else { Some(pid) }
}

fn save_from_value(
    step_id: &str,
    has_source: bool,
    src: &Value,
    spec: &BTreeMap<String, String>,
    vars: &mut BTreeMap<String, String>,
    jvars: &mut BTreeMap<String, Value>,
) -> Result<(), CheckError> {
    if spec.is_empty() {
        return Ok(());
    }
    if !has_source {
        return Err(CheckError::Harness(format!(
            "{step_id}: save declared on step without source"
        )));
    }
    for (k, ptr) in spec {
        let v = src
            .pointer(ptr)
            .ok_or_else(|| CheckError::Assertion(format!("{step_id}: save '{ptr}' missing")))?;
        let vk = format!("VAR_{}", k.to_ascii_uppercase());
        let sv = match v {
            Value::String(s) => s.clone(),
            Value::Number(_) | Value::Bool(_) => v.to_string(),
            _ => {
                return Err(CheckError::Harness(format!(
                    "{step_id}: save '{ptr}' unsupported type"
                )));
            }
        };
        vars.insert(vk.clone(), sv);
        jvars.insert(vk, v.clone());
    }
    Ok(())
}
fn check_site(step: &str, sites: &LocalSitesHarness, sa: &SiteAssert) -> Result<(), String> {
    let (blog, draft, pub_att) = sites.counts();
    for (k, exp, got) in [
        ("blogPostCount", sa.blog_post_count, blog),
        ("editorDraftCount", sa.editor_draft_count, draft),
        ("editorPublishAttempts", sa.editor_publish_attempts, pub_att),
    ] {
        if exp.is_some_and(|n| got != n) {
            return Err(format!("{step}: {k} {exp:?} != {got}"));
        }
    }
    Ok(())
}

fn check_file_assert_in_root(
    step: &str,
    sb_root: &Path,
    raw: &str,
    fa: &FileAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), CheckError> {
    let canon_root = std::fs::canonicalize(sb_root)
        .map_err(|e| CheckError::Harness(format!("{step}: canon root: {e}")))?;
    let p = std::path::PathBuf::from(raw);
    if p.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(CheckError::Harness(format!(
            "{step}: fileAssert parent traversal '{raw}'"
        )));
    }
    let rel = if !p.is_absolute() {
        p
    } else if let Ok(r) = p.strip_prefix(sb_root) {
        r.to_path_buf()
    } else if let Ok(r) = p.strip_prefix(&canon_root) {
        r.to_path_buf()
    } else {
        return Err(CheckError::Harness(format!(
            "{step}: fileAssert outside sandbox '{raw}'"
        )));
    };
    let mut comps = rel.components().peekable();
    if comps.peek().is_none() || !comps.all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(CheckError::Harness(format!(
            "{step}: invalid fileAssert path '{raw}'"
        )));
    }
    let mut cur = canon_root.clone();
    for comp in rel.components() {
        cur.push(comp.as_os_str());
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(CheckError::Harness(format!(
                        "{step}: symlink blocked in fileAssert '{raw}'"
                    )));
                }
                if !std::fs::canonicalize(&cur)
                    .map_err(|e| {
                        CheckError::Harness(format!("{step}: canon '{}': {e}", cur.display()))
                    })?
                    .starts_with(&canon_root)
                {
                    return Err(CheckError::Harness(format!(
                        "{step}: path escapes sandbox '{raw}'"
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if fa.exists {
                    return Err(CheckError::Assertion(format!(
                        "{step}: fileAssert '{}' missing",
                        cur.display()
                    )));
                }
                return Ok(());
            }
            Err(err) => {
                return Err(CheckError::Harness(format!(
                    "{step}: stat '{}': {err}",
                    cur.display()
                )));
            }
        }
    }
    if !fa.exists {
        return Err(CheckError::Assertion(format!(
            "{step}: fileAssert '{}' unexpectedly exists",
            cur.display()
        )));
    }
    let meta = std::fs::symlink_metadata(&cur)
        .map_err(|e| CheckError::Harness(format!("{step}: stat '{}': {e}", cur.display())))?;
    if !meta.file_type().is_file() {
        return Err(CheckError::Assertion(format!(
            "{step}: fileAssert '{}' is not a file",
            raw
        )));
    }
    let body = std::fs::read_to_string(&cur)
        .map_err(|e| CheckError::Harness(format!("{step}: read '{}': {e}", cur.display())))?;
    for n in &fa.contains {
        let exp = subst_str_checked(step, n, vars)?;
        if !body.contains(&exp) {
            return Err(CheckError::Assertion(format!(
                "{step}: file '{}' missing '{exp}'",
                raw
            )));
        }
    }
    for n in &fa.not_contains {
        let bad = subst_str_checked(step, n, vars)?;
        if body.contains(&bad) {
            return Err(CheckError::Assertion(format!(
                "{step}: file '{}' contained '{bad}'",
                raw
            )));
        }
    }
    Ok(())
}

fn check_file_assert(
    step: &str,
    sb: &OutOfProcessSandbox,
    fa: &FileAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), CheckError> {
    let raw = subst_str_checked(step, &fa.path, vars)?;
    check_file_assert_in_root(step, &sb.root, &raw, fa, vars)
}

fn build_cfg(
    label: String,
    spec: Option<&JourneySpec>,
    paths: &RunnerPaths,
) -> SandboxLaunchConfig {
    let provs: BTreeMap<String, FakeProviderSpec> = spec
        .filter(|s| !s.fixtures.fake_providers.is_empty())
        .map_or_else(
            || {
                SUPPORTED_PROVIDERS
                    .iter()
                    .map(|p| ((*p).into(), FakeProviderSpec::default()))
                    .collect()
            },
            |s| s.fixtures.fake_providers.clone(),
        );
    let mut cfg = SandboxLaunchConfig::minimal(label, paths, provs);
    if let Some(s) = spec {
        cfg.fake_script = s.fixtures.fake_script.clone();
        cfg.fake_af = s.fixtures.fake_af;
        cfg.fake_af_all_board = s.fixtures.fake_af_all_board.clone();
        cfg.fake_gh = s.fixtures.fake_gh;
        cfg.fake_gh_issues = s.fixtures.fake_gh_issues.clone();
        cfg.fake_gh_prs = s.fixtures.fake_gh_prs.clone();
        cfg.seed_profile_dirs = s.fixtures.seed_profile_dirs.clone();
        cfg.git_repos = s.fixtures.git_repos.clone();
        cfg.stage_skills = s.fixtures.stage_skills.clone();
    }
    cfg
}

fn check_terminal_status(
    step_id: &str,
    kind: &str,
    got: &str,
    want: Option<&str>,
    default_want: &str,
) -> Result<(), String> {
    let expected = want.unwrap_or(default_want);
    if got != expected {
        return Err(format!(
            "{step_id}: {kind} terminal status '{got}' != '{expected}'"
        ));
    }
    Ok(())
}

pub async fn run_journey_t0(
    spec: &JourneySpec,
    paths: &RunnerPaths,
) -> Result<JourneyRunReport, String> {
    run_journey_t0_classified(spec, paths)
        .await
        .map_err(JourneyError::into_message)
}

pub async fn run_journey_t0_classified(
    spec: &JourneySpec,
    paths: &RunnerPaths,
) -> Result<JourneyRunReport, JourneyError> {
    if !spec.tiers.contains(&JourneyTier::T0Fake) {
        return Err(JourneyError::Harness(format!(
            "journey '{}' does not support T0_fake",
            spec.id
        )));
    }
    let executable_steps: Vec<&crate::schema::StepSpec> = spec
        .steps
        .iter()
        .filter(|step| step.tier != StepTier::T1)
        .collect();
    if executable_steps.is_empty() {
        return Err(JourneyError::Harness(format!(
            "journey '{}' has 0 executable T0 steps",
            spec.id
        )));
    }
    let sites = LocalSitesHarness::start(&spec.fixtures.local_sites, paths.fixtures_dir.clone())
        .await
        .map_err(JourneyError::Harness)?;
    let mut sb =
        OutOfProcessSandbox::start(build_cfg(spec.id.to_ascii_lowercase(), Some(spec), paths))
            .await
            .map_err(JourneyError::Harness)?;
    let initial_profiles = sb.snapshot_profiles();
    let mut vars = sites.vars();
    for (k, v) in &sb.repos {
        vars.insert(
            format!("REPO_{}", k.to_ascii_uppercase()),
            v.display().to_string(),
        );
    }
    vars.insert("DATA_DIR".into(), sb.path("data").display().to_string());
    vars.insert(
        "WS_ROOT".into(),
        sb.path("data-workspaces").display().to_string(),
    );
    vars.insert("SANDBOX_HOME".into(), sb.path("home").display().to_string());
    let canon_root = std::fs::canonicalize(&sb.root).unwrap_or_else(|_| sb.root.clone());
    vars.insert(
        "CANON_DATA_DIR".into(),
        canon_root.join("data").display().to_string(),
    );
    vars.insert(
        "CANON_SANDBOX_HOME".into(),
        canon_root.join("home").display().to_string(),
    );
    if let Some(main_repo) = sb.repos.get("main") {
        let canon_repo =
            std::fs::canonicalize(main_repo).unwrap_or_else(|_| main_repo.to_path_buf());
        vars.insert("CANON_REPO_MAIN".into(), canon_repo.display().to_string());
    }
    let mut jvars = BTreeMap::new();
    for (id, info) in &sb.staged_skills {
        let key = id.to_ascii_uppercase().replace('-', "_");
        vars.insert(format!("SKILL_DIR_{key}"), info.dir.display().to_string());
        vars.insert(format!("SKILL_TREE_SHA_{key}"), info.tree_sha256.clone());
        vars.insert(
            format!("SKILL_INSTR_BYTES_{key}"),
            info.instructions_bytes.to_string(),
        );
        jvars.insert(
            format!("SKILL_INSTR_BYTES_{key}"),
            json!(info.instructions_bytes),
        );
        jvars.insert(format!("SKILL_MANIFEST_{key}"), info.manifest.clone());
        if let Some(bind) = &info.script_binding_sha256 {
            vars.insert(format!("SKILL_SCRIPT_BIND_{key}"), bind.clone());
        }
    }
    if !spec.fixtures.fake_script.is_empty() {
        let val = subst_val_checked(
            "fixtures.fakeScript",
            &serde_json::to_value(&spec.fixtures.fake_script)
                .map_err(|e| JourneyError::Harness(e.to_string()))?,
            &vars,
            &jvars,
        )
        .map_err(|e| JourneyError::Harness(e.into_message()))?;
        let bytes = serde_json::to_vec(&val).map_err(|e| JourneyError::Harness(e.to_string()))?;
        atomic_write_bytes(&sb.path("fake/fake-script.json"), &bytes)
            .map_err(JourneyError::Harness)?;
    }
    let mut ws = WsClientPool::connect_all(sb.port, &spec.clients)
        .await
        .map_err(JourneyError::Harness)?;
    let mut site_cookies: BTreeMap<String, String> = BTreeMap::new();
    let mut mobile_tokens: BTreeMap<String, String> = BTreeMap::new();
    let mut executed = 0usize;

    let res = async {
        let mut unsettled_async_step: Option<&str> = None;
        for (idx, step) in executable_steps.iter().enumerate() {
            let is_last_step = idx + 1 == executable_steps.len();
            let step_assert = |message: String| JourneyError::Assertion {
                step_id: step.id.clone(),
                is_last_step,
                message,
            };
            let step_precondition = |message: String| JourneyError::Precondition {
                step_id: step.id.clone(),
                is_last_step,
                message,
            };
            executed += 1;
            if let Some(crate::schema::UiStep::Cached(cached)) = &step.ui {
                use crate::ui_core::{LiveSurfaceDriver, ReplayError};
                let session = cached.session_id.as_deref().map(|id| subst_str(id, &vars));
                let mut driver = LiveSurfaceDriver::new(
                    Some(&sb.base_url),
                    session.as_deref(),
                    Some(crate::sandbox::SANDBOX_TOKEN.into()),
                );
                cached
                    .run(
                        paths
                            .ui_cache_dir
                            .as_deref()
                            .unwrap_or(Path::new(".e2e/cache")),
                        &mut driver,
                    )
                    .await
                    .map_err(|e| match e {
                        ReplayError::Harness(message) => JourneyError::Harness(message),
                        ReplayError::Assertion(message) => step_assert(message),
                    })?;
            }
            if let Some(fc) = &step.fake_control {
                apply_fake_control(&step.id, &sb, fc, &mut vars, &jvars)
                    .map_err(JourneyError::Harness)?;
            }
            if let Some(sc) = &step.server_control
                && sc.action == "restart"
            {
                sb.restart_server(sc.host_mode.as_deref())
                    .await
                    .map_err(JourneyError::Harness)?;
                mobile_tokens.clear();
                ws.reconnect_all(sb.port)
                    .await
                    .map_err(JourneyError::Harness)?;
            }
            if let Some(wa) = &step.ws_action {
                match wa.action.as_str() {
                    "disconnect" => ws.disconnect(&wa.client),
                    "reconnect" => {
                        let seq = parse_ws_from_seq(&step.id, wa.from_seq.as_ref(), &vars, &jvars)
                            .map_err(JourneyError::Harness)?;
                        ws.reconnect(sb.port, &wa.client, seq)
                            .await
                            .map_err(JourneyError::Harness)?;
                    }
                    _ => {}
                }
            }
            let mut last = Value::Null;
            if let Some(api) = &step.api {
                if let Some(target_n) = api.wait_invocations {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    loop {
                        match sb.read_invocations() {
                            Ok(recs) if recs.len() >= target_n => break,
                            Ok(_) => {}
                            Err(_) if Instant::now() < deadline => {}
                            Err(e) => return Err(JourneyError::Harness(e)),
                        }
                        if Instant::now() >= deadline {
                            return Err(step_precondition(format!(
                                "{}: timeout waiting for {target_n} invocations",
                                step.id
                            )));
                        }
                        sleep(Duration::from_millis(15)).await;
                    }
                }
                ws.drain();
                let m = Method::from_str(&api.method.to_ascii_uppercase())
                    .map_err(|e| JourneyError::Harness(e.to_string()))?;
                let path = subst_str_checked(&step.id, &api.path, &vars)
                    .map_err(|e| map_check(&step.id, is_last_step, e))?;
                let body = api
                    .body
                    .as_ref()
                    .map(|b| subst_val_checked(&step.id, b, &vars, &jvars))
                    .transpose()
                    .map_err(|e| map_check(&step.id, is_last_step, e))?;
                let poll_deadline = api
                    .wait_poll_ms
                    .map(|ms| Instant::now() + Duration::from_millis(ms));
                let resp = loop {
                    let (st, resp) = if path.starts_with("http://") {
                        let origin = url::Url::parse(&path)
                            .ok()
                            .map(|u| {
                                format!(
                                    "{}:{}",
                                    u.host_str().unwrap_or(""),
                                    u.port_or_known_default().unwrap_or(80)
                                )
                            })
                            .unwrap_or_default();
                        let ck = site_cookies.get(&origin).map(String::as_str);
                        let (st, new_ck, resp) = sb
                            .request_url_with_cookie(m.clone(), &path, ck, body.clone())
                            .await
                            .map_err(|e| JourneyError::Harness(format!("{}: {e:?}", step.id)))?;
                        if let Some(c) = new_ck {
                            site_cookies.insert(origin, c);
                        }
                        (st, resp)
                    } else if let Some(scope) = actor_mobile_scope(&step.actor) {
                        let token = match mobile_tokens.get(scope) {
                            Some(t) => t.clone(),
                            None => {
                                let t = sb
                                    .provision_mobile_token(scope)
                                    .await
                                    .map_err(JourneyError::Harness)?;
                                mobile_tokens.insert(scope.to_string(), t.clone());
                                t
                            }
                        };
                        sb.request_with_token(m.clone(), &path, &token, body.clone())
                            .await
                            .map_err(JourneyError::Harness)?
                    } else {
                        sb.request(m.clone(), &path, body.clone())
                            .await
                            .map_err(JourneyError::Harness)?
                    };
                    let code = st.as_u16();
                    if code != api.expect_status {
                        if poll_deadline.is_some_and(|dl| Instant::now() < dl) {
                            sleep(Duration::from_millis(25)).await;
                            continue;
                        }
                        return Err(classify_api_status_mismatch(
                            step,
                            is_last_step,
                            code,
                            api.expect_status,
                            &resp,
                        ));
                    }
                    let err = check_api_assertions(&step.id, api, &resp, &vars, &jvars).err();
                    match (err, poll_deadline) {
                        (None, _) => break resp,
                        (Some(CheckError::Harness(e)), _) => return Err(JourneyError::Harness(e)),
                        (Some(CheckError::Assertion(_)), Some(dl)) if Instant::now() < dl => {
                            sleep(Duration::from_millis(25)).await;
                        }
                        (Some(e), _) => return Err(map_check(&step.id, is_last_step, e)),
                    }
                };
                match api.wait_terminal.as_deref() {
                    Some("session") => {
                        let sid = resp["sessionId"]
                            .as_str()
                            .ok_or_else(|| step_precondition("missing sessionId".into()))?;
                        let snap = sb
                            .wait_for_session_terminal_classified(sid)
                            .await
                            .map_err(|e| map_check(&step.id, is_last_step, e))?;
                        let turn_st = snap["turns"]
                            .as_array()
                            .and_then(|ts| ts.last())
                            .and_then(|t| t["status"].as_str())
                            .unwrap_or("");
                        let sess_st = snap["session"]["status"].as_str().unwrap_or("");
                        let want = api.expect_terminal_status.as_deref();
                        check_terminal_status(&step.id, "session turn", turn_st, want, "completed")
                            .map_err(&step_assert)?;
                        if want.unwrap_or("completed") == "completed"
                            && matches!(sess_st, "failed" | "error")
                        {
                            return Err(step_assert(format!(
                                "{}: session terminal status '{sess_st}'",
                                step.id
                            )));
                        }
                    }
                    Some("bot") => {
                        let bid = resp["botId"]
                            .as_str()
                            .ok_or_else(|| step_precondition("missing botId".into()))?;
                        let cid = resp["conversationId"]
                            .as_str()
                            .ok_or_else(|| step_precondition("missing conversationId".into()))?;
                        let mid =
                            resp["assistantMessage"]["messageId"]
                                .as_str()
                                .ok_or_else(|| {
                                    step_precondition("missing assistantMessage.messageId".into())
                                })?;
                        let payload = sb
                            .wait_for_bot_terminal_classified(bid, cid, mid)
                            .await
                            .map_err(|e| map_check(&step.id, is_last_step, e))?;
                        let phase = payload["messages"]
                            .as_array()
                            .and_then(|arr| {
                                arr.iter().find(|m| m["messageId"].as_str() == Some(mid))
                            })
                            .and_then(|m| m["phase"].as_str())
                            .unwrap_or("");
                        check_terminal_status(
                            &step.id,
                            "bot",
                            phase,
                            api.expect_terminal_status.as_deref(),
                            "done",
                        )
                        .map_err(&step_assert)?;
                    }
                    Some("roomReplies") => {
                        let rid = resp["roomId"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| step_precondition("missing roomId".into()))?;
                        let chain = resp["message"]["chainId"]
                            .as_str()
                            .filter(|s| !s.is_empty() && resp["activeChainId"] == *s)
                            .ok_or_else(|| {
                                step_precondition("missing or mismatched sent chain".into())
                            })?;
                        let origin = resp["message"]["messageId"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| step_precondition("missing messageId".into()))?;
                        sb.wait_for_room_replies(rid, chain, origin, &api.expected_recipients)
                            .await
                            .map_err(|e| map_check(&step.id, is_last_step, e))?;
                    }
                    Some("room") => {
                        let rid = resp["roomId"]
                            .as_str()
                            .ok_or_else(|| step_precondition("missing roomId".into()))?;
                        let room = sb
                            .wait_for_room_terminal_classified(rid)
                            .await
                            .map_err(|e| map_check(&step.id, is_last_step, e))?;
                        let state = room["state"].as_str().unwrap_or("");
                        check_terminal_status(
                            &step.id,
                            "room",
                            state,
                            api.expect_terminal_status.as_deref(),
                            "COMPLETED",
                        )
                        .map_err(&step_assert)?;
                    }
                    Some("factory") => {
                        let pid = resp["projectId"]
                            .as_str()
                            .or_else(|| extract_project_id_from_path(&path))
                            .or_else(|| vars.get("VAR_PID").map(String::as_str))
                            .ok_or_else(|| step_precondition("missing projectId".into()))?;
                        let min_at = resp["updatedAt"].as_str().unwrap_or("");
                        let synchronous_pass_done = resp["action"]
                            .as_str()
                            .is_some_and(|a| matches!(a, "tick" | "scout"))
                            && resp["loop"]["lastPassAt"].is_string();
                        if synchronous_pass_done {
                            sb.wait_for_factory_tick_settled_classified(pid, min_at)
                                .await
                                .map_err(|e| map_check(&step.id, is_last_step, e))?;
                        } else {
                            sb.wait_for_factory_tick_classified(pid, min_at)
                                .await
                                .map_err(|e| map_check(&step.id, is_last_step, e))?;
                        }
                    }
                    Some("botRun") => {
                        let bid = resp["botId"]
                            .as_str()
                            .or_else(|| vars.get("VAR_BOT_ID").map(String::as_str))
                            .ok_or_else(|| step_precondition("missing botId".into()))?;
                        let rid = resp["runId"]
                            .as_str()
                            .ok_or_else(|| step_precondition("missing runId".into()))?;
                        let run = sb
                            .wait_for_bot_run_terminal_classified(bid, rid)
                            .await
                            .map_err(|e| map_check(&step.id, is_last_step, e))?;
                        let state = run["state"].as_str().unwrap_or("");
                        check_terminal_status(
                            &step.id,
                            "botRun",
                            state,
                            api.expect_terminal_status.as_deref(),
                            "DONE",
                        )
                        .map_err(&step_assert)?;
                    }
                    _ => {}
                }
                last = resp;
            }
            save_from_value(
                &step.id,
                step.api.is_some(),
                &last,
                &step.save,
                &mut vars,
                &mut jvars,
            )
            .map_err(|e| map_check(&step.id, is_last_step, e))?;
            let mut last_ws = Value::Null;
            for w in &step.ws_assert {
                let mut peq = BTreeMap::new();
                for (pk, pv) in &w.payload_eq {
                    let resolved = subst_val_checked(&step.id, pv, &vars, &jvars)
                        .map_err(|e| map_check(&step.id, is_last_step, e))?;
                    peq.insert(pk.clone(), resolved);
                }
                last_ws = ws
                    .wait_for_event_classified(&w.client, &w.event_type, w.within_ms, &peq)
                    .await
                    .map_err(|e| map_check(&step.id, is_last_step, e))?;
            }
            save_from_value(
                &step.id,
                !step.ws_assert.is_empty(),
                &last_ws,
                &step.save_ws,
                &mut vars,
                &mut jvars,
            )
            .map_err(|e| map_check(&step.id, is_last_step, e))?;
            if let Some(fa) = &step.fake_assert {
                if let Some(rec) = &fa.recording {
                    let recs = sb.read_invocations().map_err(JourneyError::Harness)?;
                    check_recording(&step.id, &recs, rec, &vars)
                        .map_err(|e| map_check(&step.id, is_last_step, e))?;
                }
                if let Some(no_inv) = &fa.no_invocations {
                    validate_no_invocations_step_pairing(step, unsettled_async_step)
                        .map_err(JourneyError::Harness)?;
                    let required: Vec<&str> = match no_inv.provider.as_deref() {
                        Some(p) => vec![p],
                        None => SUPPORTED_PROVIDERS.to_vec(),
                    };
                    for p in required {
                        if !sb.has_stubbed_provider(p) {
                            return Err(JourneyError::Harness(format!(
                                "{}: noInvocations requires stubbed provider '{p}'",
                                step.id
                            )));
                        }
                    }
                    let recs = sb
                        .read_invocations_strict()
                        .map_err(JourneyError::Harness)?;
                    check_no_invocations(&step.id, &recs, no_inv).map_err(&step_assert)?;
                }
                if let Some(af_rec) = &fa.af_recording {
                    let recs = sb.read_af_invocations().map_err(JourneyError::Harness)?;
                    check_af_recording(&step.id, &recs, af_rec, &vars)
                        .map_err(|e| map_check(&step.id, is_last_step, e))?;
                }
                if let Some(gh_rec) = &fa.gh_recording {
                    let recs = sb.read_gh_invocations().map_err(JourneyError::Harness)?;
                    check_gh_recording(&step.id, &recs, gh_rec, &vars)
                        .map_err(|e| map_check(&step.id, is_last_step, e))?;
                }
            }
            if let Some(pa) = &step.profile_assert
                && pa.unchanged
                && sb.snapshot_profiles() != initial_profiles
            {
                return Err(step_assert(format!(
                    "{}: provider profile dir mutated",
                    step.id
                )));
            }
            for db in &step.db_assert {
                let mut res_db = db.clone();
                for v in res_db.where_eq.values_mut() {
                    *v = subst_val_checked(&step.id, v, &vars, &jvars)
                        .map_err(|e| map_check(&step.id, is_last_step, e))?;
                }
                check_db_assert_classified(&sb.db_path(), &res_db)
                    .map_err(|e| map_check(&step.id, is_last_step, e))?;
            }
            if let Some(sa) = &step.site_assert {
                check_site(&step.id, &sites, sa).map_err(&step_assert)?;
            }
            for fa in &step.file_assert {
                check_file_assert(&step.id, &sb, fa, &vars)
                    .map_err(|e| map_check(&step.id, is_last_step, e))?;
            }
            if unsettled_async_step.is_none() && step_leaves_unsettled_async(step) {
                unsettled_async_step = Some(step.id.as_str());
            }
        }
        sb.read_invocations()
            .map(|recs| recs.len())
            .map_err(JourneyError::Harness)
    }
    .await;

    drop(ws);
    sites.shutdown();
    sb.shutdown().await;
    Ok(JourneyRunReport {
        id: spec.id.clone(),
        steps_executed: executed,
        invocations: res?,
    })
}

fn spawn_stdin_eof() -> tokio::sync::oneshot::Receiver<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let (mut b, mut i) = ([0u8; 64], std::io::stdin());
        while i.read(&mut b).unwrap_or(0) > 0 {}
        let _ = tx.send(());
    });
    rx
}

pub async fn serve_for_l2(
    spec: Option<&JourneySpec>,
    paths: &RunnerPaths,
    exit_with_stdin: bool,
) -> Result<(), String> {
    let kinds = spec.map_or_else(|| ALL_SITES.to_vec(), |s| s.fixtures.local_sites.clone());
    let sites = LocalSitesHarness::start(&kinds, paths.fixtures_dir.clone()).await?;
    let sb = OutOfProcessSandbox::start(build_cfg("serve-l2".into(), spec, paths)).await?;
    let repos: BTreeMap<_, _> = sb
        .repos
        .iter()
        .map(|(k, v)| (k, v.display().to_string()))
        .collect();
    let (db_p, inv_p) = (
        sb.db_path().display().to_string(),
        sb.invocations_path().display().to_string(),
    );
    let ready = json!({"ready": true, "serverUrl": sb.base_url, "port": sb.port, "token": SANDBOX_TOKEN, "dbPath": db_p, "invocationsPath": inv_p, "sites": sites.urls, "repos": repos});
    #[cfg(unix)]
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{ready}")
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())?;
    drop(out);
    #[cfg(unix)]
    let wait_term = async {
        let _ = sigterm.recv().await;
    };
    #[cfg(not(unix))]
    let wait_term = std::future::pending::<()>();
    if exit_with_stdin {
        let eof = spawn_stdin_eof();
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = wait_term => {}, _ = eof => {} }
    } else {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = wait_term => {} }
    }
    sites.shutdown();
    sb.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ApiStep;

    #[test]
    fn missing_pointer_and_invalid_from_seq_fail_loudly() {
        let mut api = ApiStep {
            method: "GET".into(),
            path: "/api/test".into(),
            expect_status: 200,
            ..ApiStep::default()
        };
        api.expect_json_not_contains
            .insert("/missingField".into(), vec!["bad".into()]);
        let err = check_api_assertions(
            "s1",
            &api,
            &json!({"other": "ok"}),
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .expect_err("missing pointer in expectJsonNotContains must fail");
        assert!(
            matches!(err, CheckError::Assertion(ref m) if m.contains("missing pointer '/missingField'"))
        );

        api.expect_json_not_contains.clear();
        api.expect_json_contains
            .insert("/missingField".into(), vec!["ok".into()]);
        let err2 = check_api_assertions(
            "s2",
            &api,
            &json!({"other": "ok"}),
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .expect_err("missing pointer in expectJsonContains must fail");
        assert!(
            matches!(err2, CheckError::Assertion(ref m) if m.contains("missing pointer '/missingField'"))
        );

        let vars = BTreeMap::from([("VAR_BAD".into(), "not-a-number".into())]);
        let jvars = BTreeMap::new();
        assert!(
            parse_ws_from_seq("s3", None, &vars, &jvars)
                .expect("none")
                .is_none()
        );
        assert_eq!(
            parse_ws_from_seq("s3", Some(&json!("42")), &vars, &jvars).expect("str num"),
            Some(42)
        );
        let seq_err = parse_ws_from_seq("s3", Some(&json!("$VAR_BAD")), &vars, &jvars)
            .expect_err("invalid fromSeq must fail");
        assert!(seq_err.contains("invalid wsAction.fromSeq"));

        assert_eq!(
            extract_project_id_from_path("/api/projects/proj-99/factory/tick"),
            Some("proj-99")
        );
        assert_eq!(extract_project_id_from_path("/api/factory/overview"), None);
    }

    #[test]
    fn file_assert_rejects_ancestor_and_leaf_symlinks() {
        let base = std::env::temp_dir().join(format!("af-file-assert-{}", std::process::id()));
        let sb_root = base.join("sandbox");
        let outside = base.join("outside");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(sb_root.join("data")).expect("sb");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(outside.join("secret.txt"), "HOST_SECRET\n").expect("secret");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, sb_root.join("data/link-dir")).expect("sym dir");
            std::os::unix::fs::symlink(
                outside.join("secret.txt"),
                sb_root.join("data/leaf-link.txt"),
            )
            .expect("sym leaf");
        }
        let vars = BTreeMap::new();
        let read_fa = FileAssert {
            path: "data/link-dir/secret.txt".into(),
            exists: true,
            contains: vec!["HOST_SECRET".into()],
            not_contains: vec![],
        };
        assert!(check_file_assert_in_root("t1", &sb_root, &read_fa.path, &read_fa, &vars).is_err());
        let absent_dir_fa = FileAssert {
            path: "data/link-dir/secret.txt".into(),
            exists: false,
            contains: vec![],
            not_contains: vec![],
        };
        assert!(
            check_file_assert_in_root("t2", &sb_root, &absent_dir_fa.path, &absent_dir_fa, &vars)
                .is_err()
        );
        let absent_leaf_fa = FileAssert {
            path: "data/leaf-link.txt".into(),
            exists: false,
            contains: vec![],
            not_contains: vec![],
        };
        assert!(
            check_file_assert_in_root("t3", &sb_root, &absent_leaf_fa.path, &absent_leaf_fa, &vars)
                .is_err()
        );
        let ok_absent = FileAssert {
            path: "data/missing.txt".into(),
            exists: false,
            contains: vec![],
            not_contains: vec![],
        };
        assert!(
            check_file_assert_in_root("t4", &sb_root, &ok_absent.path, &ok_absent, &vars).is_ok()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn expect_fail_verdict_distinguishes_assertion_pass_and_harness_error() {
        let path =
            Path::new("tests/journeys-redlist/x02-estop-must-block-automation-run.journey.json");

        let red = evaluate_expect_fail(
            "X02",
            path,
            Err(JourneyError::Assertion {
                step_id: "x2-run-under-estop".into(),
                is_last_step: true,
                message: "x2: status 200 != 403".into(),
            }),
        );
        assert_eq!(red.exit_code(), 0);
        let red_msg = red.format_message();
        assert!(red_msg.contains("still red (expected)"), "{red_msg}");
        assert!(red_msg.contains("x2: status 200 != 403"), "{red_msg}");

        let prereq = evaluate_expect_fail(
            "X02",
            path,
            Err(JourneyError::Assertion {
                step_id: "x2-create-automation".into(),
                is_last_step: false,
                message: "x2-create-automation: status 404 != 201".into(),
            }),
        );
        assert_eq!(prereq.exit_code(), 2);
        let prereq_msg = prereq.format_message();
        assert!(prereq_msg.contains("prerequisite step"), "{prereq_msg}");

        let zero_steps = evaluate_expect_fail(
            "X02",
            path,
            Ok(JourneyRunReport {
                id: "X02".into(),
                steps_executed: 0,
                invocations: 0,
            }),
        );
        assert_eq!(zero_steps.exit_code(), 2);
        assert!(zero_steps.format_message().contains("0 steps"));

        let pass = evaluate_expect_fail(
            "X02",
            path,
            Ok(JourneyRunReport {
                id: "X02".into(),
                steps_executed: 3,
                invocations: 0,
            }),
        );
        assert_eq!(pass.exit_code(), 1);
        let pass_msg = pass.format_message();
        assert!(
            pass_msg.contains("tests/journeys/regression/"),
            "{pass_msg}"
        );
        assert!(
            pass_msg.contains("x02-estop-must-block-automation-run.journey.json"),
            "{pass_msg}"
        );

        let harness = evaluate_expect_fail(
            "X02",
            path,
            Err(JourneyError::Harness("server start failed".into())),
        );
        assert_eq!(harness.exit_code(), 2);
        let harness_msg = harness.format_message();
        assert!(harness_msg.contains("harness error"), "{harness_msg}");
        assert!(harness_msg.contains("server start failed"), "{harness_msg}");

        let vars = BTreeMap::new();
        let jvars = BTreeMap::new();
        let unres = subst_str_checked("s1", "/api/automations/$VAR_MISSING/run", &vars)
            .expect_err("unresolved var");
        assert!(matches!(unres, CheckError::Harness(ref m) if m.contains("$VAR_MISSING")));

        let unres_val = subst_val_checked("s1", &json!({"id": "$VAR_NOPE"}), &vars, &jvars)
            .expect_err("unresolved var in val");
        assert!(matches!(unres_val, CheckError::Harness(ref m) if m.contains("$VAR_NOPE")));

        let mut sv = BTreeMap::new();
        let mut sjv = BTreeMap::new();
        let save_spec = BTreeMap::from([("x".into(), "/obj".into())]);
        let no_src = save_from_value(
            "s1",
            false,
            &json!({"obj": "a"}),
            &save_spec,
            &mut sv,
            &mut sjv,
        )
        .expect_err("no source");
        assert!(matches!(no_src, CheckError::Harness(_)), "{no_src:?}");

        let bad_ty = save_from_value(
            "s1",
            true,
            &json!({"obj": {"nested": 1}}),
            &save_spec,
            &mut sv,
            &mut sjv,
        )
        .expect_err("unsupported type");
        assert!(matches!(bad_ty, CheckError::Harness(ref m) if m.contains("unsupported type")));

        let missing = save_from_value("s1", true, &json!({}), &save_spec, &mut sv, &mut sjv)
            .expect_err("missing pointer");
        assert!(matches!(missing, CheckError::Assertion(ref m) if m.contains("missing")));
    }

    #[test]
    fn recording_assert_checks_bypass_flags_and_no_invocations() {
        let vars = BTreeMap::new();
        let claude_bypass = InvocationRecord {
            seq: 1,
            provider: "claude".into(),
            sandbox_flags: vec!["--dangerously-skip-permissions".into()],
            bypass_flags: vec!["--dangerously-skip-permissions".into()],
            ..InvocationRecord::default()
        };
        let codex_safe = InvocationRecord {
            seq: 2,
            provider: "codex".into(),
            sandbox_flags: vec!["--json".into()],
            bypass_flags: vec![],
            ..InvocationRecord::default()
        };
        let recs = vec![claude_bypass, codex_safe];

        assert!(
            check_recording(
                "s1",
                &recs,
                &RecordingAssert {
                    invocation_order: Some(1),
                    bypass_present: Some(true),
                    bypass_flags_contains: vec!["--dangerously-skip-permissions".into()],
                    ..RecordingAssert::default()
                },
                &vars,
            )
            .is_ok()
        );
        assert!(
            check_recording(
                "s2",
                &recs,
                &RecordingAssert {
                    invocation_order: Some(1),
                    bypass_present: Some(false),
                    ..RecordingAssert::default()
                },
                &vars,
            )
            .is_err()
        );
        assert!(
            check_recording(
                "s3",
                &recs,
                &RecordingAssert {
                    invocation_order: Some(1),
                    bypass_flags_not_contains: vec!["--dangerously-skip-permissions".into()],
                    ..RecordingAssert::default()
                },
                &vars,
            )
            .is_err()
        );
        assert!(
            check_recording(
                "s4",
                &recs,
                &RecordingAssert {
                    invocation_order: Some(2),
                    bypass_present: Some(false),
                    bypass_flags_not_contains: vec![
                        "--dangerously-bypass-approvals-and-sandbox".into()
                    ],
                    ..RecordingAssert::default()
                },
                &vars,
            )
            .is_ok()
        );
        assert!(
            check_recording(
                "s5",
                &recs,
                &RecordingAssert {
                    invocation_order: Some(2),
                    bypass_present: Some(true),
                    ..RecordingAssert::default()
                },
                &vars,
            )
            .is_err()
        );

        assert!(check_no_invocations("n0", &[], &NoInvocationsAssert { provider: None }).is_ok());
        assert!(
            check_no_invocations(
                "n1",
                &[],
                &NoInvocationsAssert {
                    provider: Some("codex".into())
                }
            )
            .is_ok()
        );
        assert!(
            check_no_invocations("n2", &recs, &NoInvocationsAssert { provider: None }).is_err()
        );
        assert!(
            check_no_invocations(
                "n3",
                &recs,
                &NoInvocationsAssert {
                    provider: Some("agy".into())
                }
            )
            .is_ok()
        );
        assert!(
            check_no_invocations(
                "n4",
                &recs,
                &NoInvocationsAssert {
                    provider: Some("codex".into())
                }
            )
            .is_err()
        );
        let cursor_rec = InvocationRecord {
            seq: 3,
            provider: "cursor".into(),
            ..InvocationRecord::default()
        };
        assert!(
            check_no_invocations(
                "n5",
                std::slice::from_ref(&cursor_rec),
                &NoInvocationsAssert { provider: None }
            )
            .is_err()
        );
        assert!(
            check_no_invocations(
                "n6",
                std::slice::from_ref(&cursor_rec),
                &NoInvocationsAssert {
                    provider: Some("cursor".into())
                }
            )
            .is_err()
        );
        assert!(
            check_no_invocations(
                "n7",
                &recs,
                &NoInvocationsAssert {
                    provider: Some("cursor".into())
                }
            )
            .is_ok()
        );
    }

    #[test]
    fn expect_fail_classifies_last_step_precondition_failures_as_harness_not_still_red() {
        let path = Path::new("tests/journeys-redlist/x99-last-step.journey.json");
        let deny_step = StepSpec {
            id: "s-deny".into(),
            api: Some(ApiStep {
                method: "POST".into(),
                path: "/api/automations/a1/run".into(),
                expect_status: 403,
                ..ApiStep::default()
            }),
            ..StepSpec::default()
        };
        let err_404 = classify_api_status_mismatch(&deny_step, true, 404, 403, &json!({}));
        assert!(matches!(err_404, JourneyError::Precondition { .. }));
        let out_404 = evaluate_expect_fail("X99", path, Err(err_404));
        assert_eq!(out_404.exit_code(), 2);
        assert!(out_404.format_message().contains("precondition failed"));

        let err_500 = classify_api_status_mismatch(&deny_step, true, 500, 403, &json!({}));
        assert_eq!(
            evaluate_expect_fail("X99", path, Err(err_500)).exit_code(),
            2
        );

        let err_200_vs_403 = classify_api_status_mismatch(&deny_step, true, 200, 403, &json!({}));
        assert!(matches!(
            err_200_vs_403,
            JourneyError::Assertion {
                is_last_step: true,
                ..
            }
        ));
        assert_eq!(
            evaluate_expect_fail("X99", path, Err(err_200_vs_403)).exit_code(),
            0
        );

        let mut downstream_step = StepSpec {
            id: "s-bot".into(),
            api: Some(ApiStep {
                method: "POST".into(),
                path: "/api/bots/b1/messages".into(),
                expect_status: 201,
                wait_terminal: Some("bot".into()),
                expect_terminal_status: Some("failed".into()),
                ..ApiStep::default()
            }),
            ..StepSpec::default()
        };
        let err_400_precond =
            classify_api_status_mismatch(&downstream_step, true, 400, 201, &json!({}));
        assert!(matches!(err_400_precond, JourneyError::Precondition { .. }));
        assert_eq!(
            evaluate_expect_fail("X99", path, Err(err_400_precond)).exit_code(),
            2
        );

        downstream_step.api = Some(ApiStep {
            method: "GET".into(),
            path: "/api/bots/b1".into(),
            expect_status: 200,
            expect_json: BTreeMap::from([("/state".into(), json!("paused"))]),
            ..ApiStep::default()
        });
        let err_json_precond =
            classify_api_status_mismatch(&downstream_step, true, 409, 200, &json!({}));
        assert!(matches!(
            err_json_precond,
            JourneyError::Precondition { .. }
        ));
        assert_eq!(
            evaluate_expect_fail("X99", path, Err(err_json_precond)).exit_code(),
            2
        );

        let promise_err = JourneyError::Assertion {
            step_id: "s-bot".into(),
            is_last_step: true,
            message: "s-bot: bot terminal status 'done' != 'failed'".into(),
        };
        assert_eq!(
            evaluate_expect_fail("X99", path, Err(promise_err)).exit_code(),
            0
        );
    }

    #[test]
    fn unresolved_var_detection_covers_all_runner_prefixes_without_shell_false_positives() {
        let vars = BTreeMap::new();
        let jvars = BTreeMap::new();
        for template in [
            "/api/projects/$VAR_MISSING",
            "$REPO_MISSING/README.md",
            "$SKILL_DIR_MISSING/SKILL.md",
            "$DATA_DIR/agentflow.db",
            "$SITE_BLOG/posts",
            "$WS_ROOT/bots/b1",
            "$SANDBOX_HOME/.config",
            "$CANON_REPO_MAIN/src",
        ] {
            let err = subst_str_checked("s-unres", template, &vars)
                .expect_err("must reject unresolved template");
            assert!(
                matches!(err, CheckError::Harness(ref m) if m.contains("unresolved variable")),
                "{template} -> {err:?}"
            );
            let val_err = subst_val_checked("s-unres", &json!({ "v": template }), &vars, &jvars)
                .expect_err("must reject unresolved val template");
            assert!(
                matches!(val_err, CheckError::Harness(ref m) if m.contains("unresolved variable")),
                "{template} -> {val_err:?}"
            );
        }
        for allowed in [
            "$HOME/.local/bin",
            "$PATH",
            "$USER",
            "$FETCHED_CONTENT",
            "cost $50 total",
        ] {
            let ok = subst_str_checked("s-ok", allowed, &vars)
                .unwrap_or_else(|e| panic!("must allow {allowed}: {e:?}"));
            assert_eq!(ok, allowed);
        }
    }
}
