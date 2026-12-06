use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::str::FromStr;

use http::Method;
use serde::Serialize;
use serde_json::{Value, json};

use crate::fake_cli::InvocationRecord;
use crate::local_sites::LocalSitesHarness;
use crate::sandbox::{OutOfProcessSandbox, RunnerPaths, SANDBOX_TOKEN, SandboxLaunchConfig};
use crate::schema::{
    FakeProviderSpec, JourneySpec, JourneyTier, LocalSiteKind, RecordingAssert,
    SUPPORTED_PROVIDERS, SiteAssert, StepTier,
};
use crate::ws_db::{WsClientPool, check_db_assert};

const ALL_SITES: [LocalSiteKind; 3] = [
    LocalSiteKind::LocalFakeBlog,
    LocalSiteKind::LocalFakeEditor,
    LocalSiteKind::LocalResearchFixtures,
];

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

fn subst_val(val: &Value, vars: &BTreeMap<String, String>) -> Value {
    match val {
        Value::String(s) => Value::String(subst_str(s, vars)),
        Value::Array(a) => Value::Array(a.iter().map(|v| subst_val(v, vars)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), subst_val(v, vars)))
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
    let eqs = [
        ("provider", e.provider.as_deref(), Some(r.provider.as_str())),
        ("model", e.model.as_deref(), r.model.as_deref()),
        ("effort", e.effort.as_deref(), r.effort.as_deref()),
    ];
    for (k, w, g) in eqs {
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
    let checks = [
        ("instructions", instr, &e.instructions_contains, true),
        ("instructions", instr, &e.instructions_not_contains, false),
        ("prompt", r.prompt_text.as_str(), &e.prompt_contains, true),
    ];
    for (lbl, hay, ns, want) in checks {
        if let Some(bad) = ns
            .iter()
            .map(|n| subst_str(n, vars))
            .find(|s| hay.contains(s) != want)
        {
            return Err(format!("{step}: {lbl} mismatch '{bad}'"));
        }
    }
    if e.resume_token_present
        .is_some_and(|w| r.resume_token.is_some() != w)
    {
        return Err(format!("{step}: resumeToken {:?}", r.resume_token));
    }
    if let Some(f) = e
        .sandbox_flags_contains
        .iter()
        .find(|f| !r.sandbox_flags.iter().any(|x| x.contains(*f)))
    {
        return Err(format!("{step}: missing flag '{f}'"));
    }
    if let Some(d) = e
        .readable_dirs_contains
        .iter()
        .map(|d| subst_str(d, vars))
        .find(|s| !r.readable_dirs.iter().any(|x| x.contains(s)))
    {
        return Err(format!("{step}: missing dir '{d}'"));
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
        cfg.git_repos = s.fixtures.git_repos.clone();
    }
    cfg
}

pub async fn run_journey_t0(
    spec: &JourneySpec,
    paths: &RunnerPaths,
) -> Result<JourneyRunReport, String> {
    if !spec.tiers.contains(&JourneyTier::T0Fake) {
        return Err(format!("journey '{}' does not support T0_fake", spec.id));
    }
    let sites = LocalSitesHarness::start(&spec.fixtures.local_sites).await?;
    let sb = OutOfProcessSandbox::start(build_cfg(spec.id.to_ascii_lowercase(), Some(spec), paths))
        .await?;
    let mut vars = sites.vars();
    for (k, v) in &sb.repos {
        vars.insert(
            format!("REPO_{}", k.to_ascii_uppercase()),
            v.display().to_string(),
        );
    }
    let mut ws = WsClientPool::connect_all(sb.port, &spec.clients).await?;
    let mut executed = 0usize;

    let res = async {
        for step in &spec.steps {
            if step.tier == StepTier::T1 {
                continue;
            }
            executed += 1;
            let mut last = Value::Null;
            if let Some(api) = &step.api {
                let m = Method::from_str(&api.method.to_ascii_uppercase())
                    .map_err(|e| e.to_string())?;
                let path = subst_str(&api.path, &vars);
                let body = api.body.as_ref().map(|b| subst_val(b, &vars));
                let (st, resp) = if path.starts_with("http://") {
                    sb.request_url(m, &path, body, false)
                        .await
                        .map_err(|e| format!("{}: {e:?}", step.id))?
                } else {
                    sb.request(m, &path, body).await?
                };
                if st.as_u16() != api.expect_status {
                    return Err(format!(
                        "{}: status {} != {}",
                        step.id,
                        st.as_u16(),
                        api.expect_status
                    ));
                }
                for (ptr, want) in &api.expect_json {
                    let got = resp.pointer(ptr).cloned().unwrap_or(Value::Null);
                    if got != subst_val(want, &vars) {
                        return Err(format!("{}: json '{ptr}' got {got}", step.id));
                    }
                }
                if api.wait_terminal.as_deref() == Some("session") {
                    let sid = resp["sessionId"].as_str().ok_or("missing sessionId")?;
                    let _ = sb.wait_for_session_terminal(sid).await?;
                }
                last = resp;
            }
            for (k, ptr) in &step.save {
                let s = last
                    .pointer(ptr)
                    .and_then(Value::as_str)
                    .ok_or("save pointer not string")?;
                vars.insert(format!("VAR_{}", k.to_ascii_uppercase()), s.into());
            }
            for w in &step.ws_assert {
                ws.wait_for_event(&w.client, &w.event_type, w.within_ms)
                    .await?;
            }
            if let Some(fa) = &step.fake_assert {
                check_recording(&step.id, &sb.read_invocations()?, &fa.recording, &vars)?;
            }
            for db in &step.db_assert {
                check_db_assert(&sb.db_path(), db)?;
            }
            if let Some(sa) = &step.site_assert {
                check_site(&step.id, &sites, sa)?;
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

pub async fn serve_for_l2(
    spec: Option<&JourneySpec>,
    paths: &RunnerPaths,
    exit_with_stdin: bool,
) -> Result<(), String> {
    let kinds = spec.map_or_else(|| ALL_SITES.to_vec(), |s| s.fixtures.local_sites.clone());
    let sites = LocalSitesHarness::start(&kinds).await?;
    let sb = OutOfProcessSandbox::start(build_cfg("serve-l2".into(), spec, paths)).await?;
    let repos: BTreeMap<_, _> = sb
        .repos
        .iter()
        .map(|(k, v)| (k.clone(), v.display().to_string()))
        .collect();
    let (db_p, inv_p) = (
        sb.db_path().display().to_string(),
        sb.invocations_path().display().to_string(),
    );
    let ready = json!({"ready": true, "serverUrl": sb.base_url, "port": sb.port, "token": SANDBOX_TOKEN, "dbPath": db_p, "invocationsPath": inv_p, "sites": sites.urls, "repos": repos});
    let mut out = std::io::stdout().lock();
    writeln!(out, "{ready}")
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())?;
    drop(out);
    if exit_with_stdin {
        let eof = tokio::task::spawn_blocking(|| {
            let (mut b, mut i) = ([0u8; 64], std::io::stdin());
            while i.read(&mut b).unwrap_or(0) > 0 {}
        });
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = eof => {} }
    } else {
        let _ = tokio::signal::ctrl_c().await;
    }
    sites.shutdown();
    sb.shutdown().await;
    Ok(())
}
