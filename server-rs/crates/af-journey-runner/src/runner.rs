use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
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
    JourneyTier, RecordingAssert, SUPPORTED_PROVIDERS, SiteAssert, StepTier,
};
use crate::ws_db::{WsClientPool, check_db_assert};

const ALL_SITES: [LocalSiteKind; 3] = [LocalFakeBlog, LocalFakeEditor, LocalResearchFixtures];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyRunReport {
    pub id: String,
    pub steps_executed: usize,
    pub invocations: usize,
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

fn check_recording(
    step: &str,
    recs: &[InvocationRecord],
    e: &RecordingAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), String> {
    let r = match e.invocation_order {
        Some(o) => recs
            .iter()
            .find(|r| r.seq == o)
            .ok_or_else(|| format!("{step}: seq {o}"))?,
        None => recs
            .last()
            .ok_or_else(|| format!("{step}: no invocations"))?,
    };
    let resolved_provider = e.provider.as_deref().map(|v| subst_str(v, vars));
    let resolved_model = e.model.as_deref().map(|v| subst_str(v, vars));
    let resolved_effort = e.effort.as_deref().map(|v| subst_str(v, vars));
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
            return Err(format!("{step}: {k} {w:?} != {g:?}"));
        }
    }
    let acct = r.account_env_key.as_deref().unwrap_or("");
    if e.account_env_key_prefix
        .as_deref()
        .is_some_and(|p| !acct.starts_with(p))
    {
        return Err(format!("{step}: accountEnvKey '{acct}'"));
    }
    let instr = r.instructions_text.as_deref().unwrap_or("");
    let miss = |ns: &[String], h: &str, want: bool| {
        ns.iter()
            .map(|n| subst_str(n, vars))
            .find(|s| h.contains(s) != want)
    };
    for (lbl, hay, ns, want) in [
        ("instructions", instr, &e.instructions_contains, true),
        ("instructions", instr, &e.instructions_not_contains, false),
        ("prompt", &r.prompt_text, &e.prompt_contains, true),
        ("prompt", &r.prompt_text, &e.prompt_not_contains, false),
    ] {
        if let Some(b) = miss(ns, hay, want) {
            return Err(format!("{step}: {lbl} '{b}' (want={want})"));
        }
    }
    if e.resume_token_present
        .is_some_and(|w| r.resume_token.is_some() != w)
    {
        return Err(format!("{step}: resumeToken {:?}", r.resume_token));
    }
    let has_any = |hs: &[String], needle: &str| hs.iter().any(|x| x.contains(needle));
    for f in &e.sandbox_flags_contains {
        let exp = subst_str(f, vars);
        if !has_any(&r.sandbox_flags, &exp) {
            return Err(format!("{step}: missing flag '{exp}'"));
        }
    }
    for f in &e.sandbox_flags_not_contains {
        let bad = subst_str(f, vars);
        if has_any(&r.sandbox_flags, &bad) {
            return Err(format!("{step}: forbidden flag '{bad}'"));
        }
    }
    let mut d_it = e.readable_dirs_contains.iter().map(|d| subst_str(d, vars));
    if let Some(d) = d_it.find(|s| !has_any(&r.readable_dirs, s)) {
        return Err(format!("{step}: missing dir '{d}'"));
    }
    let cwd = r.cwd.as_deref().unwrap_or("");
    for needle in &e.cwd_contains {
        let exp = subst_str(needle, vars);
        if !cwd.contains(&exp) {
            return Err(format!("{step}: cwd '{cwd}' missing '{exp}'"));
        }
    }
    for needle in &e.cwd_not_contains {
        let bad = subst_str(needle, vars);
        if cwd.contains(&bad) {
            return Err(format!("{step}: cwd '{cwd}' contained forbidden '{bad}'"));
        }
    }
    for tool in &e.mcp_calls_contains {
        let exp = subst_str(tool, vars);
        if !r.mcp_calls.iter().any(|c| c == &exp) {
            return Err(format!(
                "{step}: missing mcp call '{exp}' in {:?}",
                r.mcp_calls
            ));
        }
    }
    Ok(())
}

fn check_af_recording(
    step: &str,
    recs: &[AfInvocationRecord],
    e: &AfRecordingAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), String> {
    if let Some(absent) = &e.absent_command {
        if recs.iter().any(|rec| rec.command == *absent) {
            return Err(format!("{step}: unexpected af command '{absent}'"));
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
            return Err(format!(
                "{step}: af count {matched} != {expected_count} (cmd={:?})",
                e.command
            ));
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
            .ok_or_else(|| format!("{step}: af seq {o}"))?,
        None => recs
            .last()
            .ok_or_else(|| format!("{step}: no af invocations"))?,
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
            let exp = subst_str(raw, vars);
            if g != Some(exp.as_str()) {
                return Err(format!("{step}: af {k} '{exp}' != {g:?}"));
            }
        }
    }
    for needle in &e.argv_contains {
        let exp = subst_str(needle, vars);
        if !r.argv.iter().any(|a| a.contains(&exp)) {
            return Err(format!("{step}: af argv missing '{exp}' in {:?}", r.argv));
        }
    }
    Ok(())
}

fn check_gh_recording(
    step: &str,
    recs: &[GhInvocationRecord],
    e: &GhRecordingAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), String> {
    if let Some(absent) = &e.absent_command {
        if recs.iter().any(|rec| rec.command == *absent) {
            return Err(format!("{step}: unexpected gh command '{absent}'"));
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
            return Err(format!(
                "{step}: gh count {matched} != {expected_count} (cmd={:?})",
                e.command
            ));
        }
        if e.invocation_order.is_none() && e.argv_contains.is_empty() {
            return Ok(());
        }
    }
    let r = match e.invocation_order {
        Some(o) => recs
            .iter()
            .find(|r| r.seq == o)
            .ok_or_else(|| format!("{step}: gh seq {o}"))?,
        None => recs
            .last()
            .ok_or_else(|| format!("{step}: no gh invocations"))?,
    };
    if let Some(cmd) = e.command.as_deref()
        && r.command != cmd
    {
        return Err(format!("{step}: gh command '{cmd}' != '{}'", r.command));
    }
    for needle in &e.argv_contains {
        let exp = subst_str(needle, vars);
        if !r.argv.iter().any(|a| a.contains(&exp)) {
            return Err(format!("{step}: gh argv missing '{exp}' in {:?}", r.argv));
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
) -> Result<(), String> {
    for (ptr, want) in &api.expect_json {
        let got = resp.pointer(ptr).cloned().unwrap_or(Value::Null);
        if got != subst_val(want, vars, jvars) {
            return Err(format!("{step_id}: json '{ptr}' got {got}"));
        }
    }
    let text_at = |ptr: &str| -> Result<String, String> {
        let val = if ptr.is_empty() {
            Some(resp)
        } else {
            resp.pointer(ptr)
        };
        match val {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(v) => Ok(v.to_string()),
            None => Err(format!("{step_id}: missing pointer '{ptr}' in {resp}")),
        }
    };
    for (ptr, needles) in &api.expect_json_contains {
        let hay = text_at(ptr)?;
        for n in needles {
            let exp = subst_str(n, vars);
            if !hay.contains(&exp) {
                return Err(format!("{step_id}: '{ptr}' missing '{exp}' in '{hay}'"));
            }
        }
    }
    for (ptr, needles) in &api.expect_json_not_contains {
        let hay = text_at(ptr)?;
        for n in needles {
            let bad = subst_str(n, vars);
            if hay.contains(&bad) {
                return Err(format!("{step_id}: '{ptr}' unexpectedly contained '{bad}'"));
            }
        }
    }
    for ptr in &api.expect_json_absent {
        if resp.pointer(ptr).is_some_and(|v| !v.is_null()) {
            return Err(format!("{step_id}: expected '{ptr}' absent"));
        }
    }
    if !api.expect_response_not_contains.is_empty() {
        let raw = resp.to_string();
        for n in &api.expect_response_not_contains {
            let bad = subst_str(n, vars);
            if raw.contains(&bad) {
                return Err(format!("{step_id}: response contained forbidden '{bad}'"));
            }
        }
    }
    for (ptr, matcher) in &api.expect_array_any {
        let arr = if ptr.is_empty() {
            resp.as_array()
        } else {
            resp.pointer(ptr).and_then(Value::as_array)
        }
        .ok_or_else(|| format!("{step_id}: '{ptr}' is not an array"))?;
        let m = subst_val(matcher, vars, jvars);
        if !arr.iter().any(|el| item_matches(el, &m)) {
            return Err(format!(
                "{step_id}: '{ptr}' has no element matching {m} in {}",
                Value::Array(arr.clone())
            ));
        }
    }
    for (ptr, matcher) in &api.expect_array_none {
        let arr = if ptr.is_empty() {
            resp.as_array()
        } else {
            resp.pointer(ptr).and_then(Value::as_array)
        }
        .ok_or_else(|| format!("{step_id}: '{ptr}' is not an array"))?;
        let m = subst_val(matcher, vars, jvars);
        if arr.iter().any(|el| item_matches(el, &m)) {
            return Err(format!("{step_id}: '{ptr}' matched forbidden element {m}"));
        }
    }
    Ok(())
}

fn apply_fake_control(
    sb: &OutOfProcessSandbox,
    fc: &FakeControl,
    vars: &mut BTreeMap<String, String>,
    jvars: &BTreeMap<String, Value>,
) -> Result<(), String> {
    let fake_dir = sb.path("fake");
    if let Some(rules) = &fc.update_script {
        let val = subst_val(
            &serde_json::to_value(rules).map_err(|e| e.to_string())?,
            vars,
            jvars,
        );
        let bytes = serde_json::to_vec(&val).map_err(|e| e.to_string())?;
        atomic_write_bytes(&fake_dir.join("fake-script.json"), &bytes)?;
    }
    if let Some(issues) = &fc.gh_issues {
        let val = subst_val(
            &serde_json::to_value(issues).map_err(|e| e.to_string())?,
            vars,
            jvars,
        );
        let bytes = serde_json::to_vec(&val).map_err(|e| e.to_string())?;
        atomic_write_bytes(&fake_dir.join("gh-issues.json"), &bytes)?;
    }
    if let Some(prs) = &fc.gh_prs {
        let val = subst_val(
            &serde_json::to_value(prs).map_err(|e| e.to_string())?,
            vars,
            jvars,
        );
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
    let val = subst_val(raw, vars, jvars);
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
    src: &Value,
    spec: &BTreeMap<String, String>,
    vars: &mut BTreeMap<String, String>,
    jvars: &mut BTreeMap<String, Value>,
) -> Result<(), String> {
    for (k, ptr) in spec {
        let v = src
            .pointer(ptr)
            .ok_or_else(|| format!("{step_id}: save '{ptr}' missing"))?;
        let vk = format!("VAR_{}", k.to_ascii_uppercase());
        let sv = match v {
            Value::String(s) => s.clone(),
            Value::Number(_) | Value::Bool(_) => v.to_string(),
            _ => return Err(format!("{step_id}: save '{ptr}' unsupported type")),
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
) -> Result<(), String> {
    let canon_root =
        std::fs::canonicalize(sb_root).map_err(|e| format!("{step}: canon root: {e}"))?;
    let p = std::path::PathBuf::from(raw);
    if p.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!("{step}: fileAssert parent traversal '{raw}'"));
    }
    let rel = if !p.is_absolute() {
        p
    } else if let Ok(r) = p.strip_prefix(sb_root) {
        r.to_path_buf()
    } else if let Ok(r) = p.strip_prefix(&canon_root) {
        r.to_path_buf()
    } else {
        return Err(format!("{step}: fileAssert outside sandbox '{raw}'"));
    };
    let mut comps = rel.components().peekable();
    if comps.peek().is_none() || !comps.all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(format!("{step}: invalid fileAssert path '{raw}'"));
    }
    let mut cur = canon_root.clone();
    for comp in rel.components() {
        cur.push(comp.as_os_str());
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("{step}: symlink blocked in fileAssert '{raw}'"));
                }
                if !std::fs::canonicalize(&cur)
                    .map_err(|e| format!("{step}: canon '{}': {e}", cur.display()))?
                    .starts_with(&canon_root)
                {
                    return Err(format!("{step}: path escapes sandbox '{raw}'"));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if fa.exists {
                    return Err(format!("{step}: fileAssert '{}' missing", cur.display()));
                }
                return Ok(());
            }
            Err(err) => return Err(format!("{step}: stat '{}': {err}", cur.display())),
        }
    }
    if !fa.exists {
        return Err(format!(
            "{step}: fileAssert '{}' unexpectedly exists",
            cur.display()
        ));
    }
    let meta = std::fs::symlink_metadata(&cur)
        .map_err(|e| format!("{step}: stat '{}': {e}", cur.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("{step}: fileAssert '{}' is not a file", raw));
    }
    let body = std::fs::read_to_string(&cur)
        .map_err(|e| format!("{step}: read '{}': {e}", cur.display()))?;
    for n in &fa.contains {
        let exp = subst_str(n, vars);
        if !body.contains(&exp) {
            return Err(format!("{step}: file '{}' missing '{exp}'", raw));
        }
    }
    for n in &fa.not_contains {
        let bad = subst_str(n, vars);
        if body.contains(&bad) {
            return Err(format!("{step}: file '{}' contained '{bad}'", raw));
        }
    }
    Ok(())
}

fn check_file_assert(
    step: &str,
    sb: &OutOfProcessSandbox,
    fa: &FileAssert,
    vars: &BTreeMap<String, String>,
) -> Result<(), String> {
    let raw = subst_str(&fa.path, vars);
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
    if !spec.tiers.contains(&JourneyTier::T0Fake) {
        return Err(format!("journey '{}' does not support T0_fake", spec.id));
    }
    let sites =
        LocalSitesHarness::start(&spec.fixtures.local_sites, paths.fixtures_dir.clone()).await?;
    let mut sb =
        OutOfProcessSandbox::start(build_cfg(spec.id.to_ascii_lowercase(), Some(spec), paths))
            .await?;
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
        let val = subst_val(
            &serde_json::to_value(&spec.fixtures.fake_script).map_err(|e| e.to_string())?,
            &vars,
            &jvars,
        );
        let bytes = serde_json::to_vec(&val).map_err(|e| e.to_string())?;
        atomic_write_bytes(&sb.path("fake/fake-script.json"), &bytes)?;
    }
    let mut ws = WsClientPool::connect_all(sb.port, &spec.clients).await?;
    let mut site_cookies: BTreeMap<String, String> = BTreeMap::new();
    let mut executed = 0usize;

    let res = async {
        for step in &spec.steps {
            if step.tier == StepTier::T1 {
                continue;
            }
            executed += 1;
            if let Some(fc) = &step.fake_control {
                apply_fake_control(&sb, fc, &mut vars, &jvars)?;
            }
            if let Some(sc) = &step.server_control
                && sc.action == "restart"
            {
                sb.restart_server(sc.host_mode.as_deref()).await?;
                ws.reconnect_all(sb.port).await?;
            }
            if let Some(wa) = &step.ws_action {
                match wa.action.as_str() {
                    "disconnect" => ws.disconnect(&wa.client),
                    "reconnect" => {
                        let seq = parse_ws_from_seq(&step.id, wa.from_seq.as_ref(), &vars, &jvars)?;
                        ws.reconnect(sb.port, &wa.client, seq).await?;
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
                            Err(e) => return Err(e),
                        }
                        if Instant::now() >= deadline {
                            return Err(format!(
                                "{}: timeout waiting for {target_n} invocations",
                                step.id
                            ));
                        }
                        sleep(Duration::from_millis(15)).await;
                    }
                }
                ws.drain();
                let m = Method::from_str(&api.method.to_ascii_uppercase())
                    .map_err(|e| e.to_string())?;
                let path = subst_str(&api.path, &vars);
                let body = api.body.as_ref().map(|b| subst_val(b, &vars, &jvars));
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
                            .map_err(|e| format!("{}: {e:?}", step.id))?;
                        if let Some(c) = new_ck {
                            site_cookies.insert(origin, c);
                        }
                        (st, resp)
                    } else {
                        sb.request(m.clone(), &path, body.clone()).await?
                    };
                    let code = st.as_u16();
                    let err = if code != api.expect_status {
                        Some(format!(
                            "{}: status {code} != {} ({resp})",
                            step.id, api.expect_status
                        ))
                    } else {
                        check_api_assertions(&step.id, api, &resp, &vars, &jvars).err()
                    };
                    match (err, poll_deadline) {
                        (None, _) => break resp,
                        (Some(_), Some(dl)) if Instant::now() < dl => {
                            sleep(Duration::from_millis(25)).await;
                        }
                        (Some(e), _) => return Err(e),
                    }
                };
                match api.wait_terminal.as_deref() {
                    Some("session") => {
                        let sid = resp["sessionId"].as_str().ok_or("missing sessionId")?;
                        let snap = sb.wait_for_session_terminal(sid).await?;
                        let turn_st = snap["turns"]
                            .as_array()
                            .and_then(|ts| ts.last())
                            .and_then(|t| t["status"].as_str())
                            .unwrap_or("");
                        let sess_st = snap["session"]["status"].as_str().unwrap_or("");
                        let want = api.expect_terminal_status.as_deref();
                        check_terminal_status(
                            &step.id,
                            "session turn",
                            turn_st,
                            want,
                            "completed",
                        )?;
                        if want.unwrap_or("completed") == "completed"
                            && matches!(sess_st, "failed" | "error")
                        {
                            return Err(format!(
                                "{}: session terminal status '{sess_st}'",
                                step.id
                            ));
                        }
                    }
                    Some("bot") => {
                        let bid = resp["botId"].as_str().ok_or("missing botId")?;
                        let cid = resp["conversationId"]
                            .as_str()
                            .ok_or("missing conversationId")?;
                        let mid = resp["assistantMessage"]["messageId"]
                            .as_str()
                            .ok_or("missing assistantMessage.messageId")?;
                        let payload = sb.wait_for_bot_terminal(bid, cid, mid).await?;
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
                        )?;
                    }
                    Some("room") => {
                        let rid = resp["roomId"].as_str().ok_or("missing roomId")?;
                        let room = sb.wait_for_room_terminal(rid).await?;
                        let state = room["state"].as_str().unwrap_or("");
                        check_terminal_status(
                            &step.id,
                            "room",
                            state,
                            api.expect_terminal_status.as_deref(),
                            "COMPLETED",
                        )?;
                    }
                    Some("factory") => {
                        let pid = resp["projectId"]
                            .as_str()
                            .or_else(|| extract_project_id_from_path(&path))
                            .or_else(|| vars.get("VAR_PID").map(String::as_str))
                            .ok_or("missing projectId")?;
                        let min_at = resp["updatedAt"].as_str().unwrap_or("");
                        let synchronous_pass_done = resp["action"]
                            .as_str()
                            .is_some_and(|a| matches!(a, "tick" | "scout"))
                            && resp["loop"]["lastPassAt"].is_string();
                        if synchronous_pass_done {
                            sb.wait_for_factory_tick_settled(pid, min_at).await?;
                        } else {
                            sb.wait_for_factory_tick(pid, min_at).await?;
                        }
                    }
                    Some("botRun") => {
                        let bid = resp["botId"]
                            .as_str()
                            .or_else(|| vars.get("VAR_BOT_ID").map(String::as_str))
                            .ok_or("missing botId")?;
                        let rid = resp["runId"].as_str().ok_or("missing runId")?;
                        let run = sb.wait_for_bot_run_terminal(bid, rid).await?;
                        let state = run["state"].as_str().unwrap_or("");
                        check_terminal_status(
                            &step.id,
                            "botRun",
                            state,
                            api.expect_terminal_status.as_deref(),
                            "DONE",
                        )?;
                    }
                    _ => {}
                }
                last = resp;
            }
            save_from_value(&step.id, &last, &step.save, &mut vars, &mut jvars)?;
            let mut last_ws = Value::Null;
            for w in &step.ws_assert {
                let mut peq = BTreeMap::new();
                for (pk, pv) in &w.payload_eq {
                    peq.insert(pk.clone(), subst_val(pv, &vars, &jvars));
                }
                last_ws = ws
                    .wait_for_event(&w.client, &w.event_type, w.within_ms, &peq)
                    .await?;
            }
            save_from_value(&step.id, &last_ws, &step.save_ws, &mut vars, &mut jvars)?;
            if let Some(fa) = &step.fake_assert {
                if let Some(rec) = &fa.recording {
                    check_recording(&step.id, &sb.read_invocations()?, rec, &vars)?;
                }
                if let Some(af_rec) = &fa.af_recording {
                    check_af_recording(&step.id, &sb.read_af_invocations()?, af_rec, &vars)?;
                }
                if let Some(gh_rec) = &fa.gh_recording {
                    check_gh_recording(&step.id, &sb.read_gh_invocations()?, gh_rec, &vars)?;
                }
            }
            if let Some(pa) = &step.profile_assert
                && pa.unchanged
                && sb.snapshot_profiles() != initial_profiles
            {
                return Err(format!("{}: provider profile dir mutated", step.id));
            }
            for db in &step.db_assert {
                let mut res_db = db.clone();
                res_db
                    .where_eq
                    .values_mut()
                    .for_each(|v| *v = subst_val(v, &vars, &jvars));
                check_db_assert(&sb.db_path(), &res_db)?;
            }
            if let Some(sa) = &step.site_assert {
                check_site(&step.id, &sites, sa)?;
            }
            for fa in &step.file_assert {
                check_file_assert(&step.id, &sb, fa, &vars)?;
            }
        }
        Ok::<_, String>(sb.read_invocations()?.len())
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
        assert!(err.contains("missing pointer '/missingField'"));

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
        assert!(err2.contains("missing pointer '/missingField'"));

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
}
