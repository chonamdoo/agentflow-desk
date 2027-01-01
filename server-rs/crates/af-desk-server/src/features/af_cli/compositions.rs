use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_desk_db::write::sha256_lower_hex;
use af_desk_db::{DbError, DeskDb, ProjectionReader, read_settings_json};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::features::af_cli::context::AfHttpContext;
use crate::http_primitives::parse_json_body_opts;
use crate::http_primitives::parse_json_body_or_empty_obj_opts;
use crate::http_primitives::{parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::session_runner::resolve_workflow_models;

use super::cli::{AfInvokeError, resolve_af_executable};

const AF_COMPOSITION_MAX_BYTES: usize = 64 * 1024;
const AF_DECL_CHECK_TIMEOUT: Duration = Duration::from_secs(10);
pub const CUSTOM_WORKFLOW_CAPABILITY: &str = "afdesk/5";
pub const CUSTOM_REPORT_WORKFLOW_CAPABILITY: &str = "afdesk/12";
static COMP_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

const BUILTIN_IDS: &[&str] = &[
    "core-stage1",
    "bugfix",
    "refactor",
    "figure-out",
    "doc-stage1",
    "parallel",
    "orchestrate",
];

pub(crate) fn known_composition_step_ids(flow_key: &str) -> Option<Vec<String>> {
    let norm = crate::session_runner::normalize_workflow_default_key(flow_key);
    let seed = BUILTIN_SEEDS.iter().find(|seed| seed.id == norm)?;
    let nodes: Value = serde_json::from_str(seed.nodes_json).ok()?;
    let arr = nodes.as_array()?;
    let ids = arr
        .iter()
        .filter_map(|node| node.get("name").and_then(Value::as_str))
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    (!ids.is_empty()).then_some(ids)
}

pub(crate) async fn resolve_composition_step_ids(
    data_dir: &Path,
    project_root: &Path,
    flow_key: &str,
) -> Option<Vec<String>> {
    if let Some(steps) = known_composition_step_ids(flow_key) {
        return Some(steps);
    }
    let norm = crate::session_runner::normalize_workflow_default_key(flow_key);
    if norm.is_empty() || norm.contains('/') || norm.contains("..") {
        return None;
    }
    let item = read_custom_item(data_dir, project_root, &norm, false)
        .await
        .ok()?
        .into_item();
    if item.get("valid").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let nodes = item.get("nodes")?.as_array()?;
    let ids = nodes
        .iter()
        .filter_map(|node| node.get("name").and_then(Value::as_str))
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    (!ids.is_empty()).then_some(ids)
}

struct BuiltinSeed {
    id: &'static str,
    label: &'static str,
    summary: &'static str,
    disposition: &'static str,
    cloneable: bool,
    yaml: &'static str,
    clone_yaml: Option<&'static str>,
    nodes_json: &'static str,
    edges_json: &'static str,
}

const BUILTIN_SEEDS: &[BuiltinSeed] = &[
    BuiltinSeed {
        id: "core-stage1",
        label: "기본 개발 흐름",
        summary: "요구사항 정리 → 작업 계획 → 구현 → 자동 검증 → 코드 리뷰(2명) → 요구사항 확인 → PR 완료",
        disposition: "pr",
        cloneable: true,
        yaml: concat!(
            "id: core-stage1\n",
            "version: 1\n",
            "kind: graph\n",
            "description: stage-1 run — spec, one-task plan, the bound session's work, controller verify, two reviewers, spec check, done\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:       {kind: spec, phase: spec_pending}\n",
            "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}\n",
            "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  verify:     {kind: verify, phase: verifying, scope: run}\n",
            "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  done:       {kind: done, disposition: pr}\n",
            "routes:\n",
            "  spec:       {baselined: plan}\n",
            "  plan:       {validated: work}\n",
            "  work:       {exited: verify}\n",
            "  verify:     {green: review, fail: work, error: '@blocked'}\n",
            "  review:     {approve: spec_check, request-changes: work}\n",
            "  spec_check: {met: done, unmet: plan}\n",
        ),
        clone_yaml: None,
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"plan","kind":"plan","phase":"planned","scope":"run","collector":true,"roundsMax":"policy.max_plan_revs","params":{"max_tasks":1}},
            {"name":"work","kind":"agent_step","phase":"executing","scope":"run","collector":true,"roundsMax":"policy.review_rounds_max","params":{"workspace":"integration","prompt_ref":"prompts/work.md"}},
            {"name":"verify","kind":"verify","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"review","kind":"review","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{"min_approvals":2}},
            {"name":"spec_check","kind":"spec_check","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"pr"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"plan","edgeClass":"forward","collector":null,"generated":false},
            {"from":"plan","key":"validated","to":"work","edgeClass":"forward","collector":null,"generated":false},
            {"from":"work","key":"exited","to":"verify","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify","key":"green","to":"review","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify","key":"fail","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"verify","key":"error","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review","key":"approve","to":"spec_check","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review","key":"request-changes","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"spec_check","key":"met","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"spec_check","key":"unmet","to":"plan","edgeClass":"rework","collector":"plan","generated":false}
        ]"#,
    },
    BuiltinSeed {
        id: "bugfix",
        label: "버그 수정",
        summary: "재현 테스트로 버그를 먼저 확인한 뒤 수정·자동 검증·코드 리뷰를 거쳐 PR로 완료합니다.",
        disposition: "pr",
        cloneable: true,
        yaml: concat!(
            "id: bugfix\n",
            "version: 1\n",
            "kind: graph\n",
            "description: bug-fix run — spec, one-task plan with its reproduction test, work, controller RED/GREEN check, verify, two reviewers, spec check, done\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:       {kind: spec, phase: spec_pending}\n",
            "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}\n",
            "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  test_first: {kind: test_first, phase: verifying}\n",
            "  verify:     {kind: verify, phase: verifying, scope: run}\n",
            "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  done:       {kind: done, disposition: pr}\n",
            "routes:\n",
            "  spec:       {baselined: plan}\n",
            "  plan:       {validated: work}\n",
            "  work:       {exited: test_first}\n",
            "  test_first: {green: verify, missing: work}\n",
            "  verify:     {green: review, fail: work, error: '@blocked'}\n",
            "  review:     {approve: spec_check, request-changes: work}\n",
            "  spec_check: {met: done, unmet: plan}\n",
        ),
        clone_yaml: None,
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"plan","kind":"plan","phase":"planned","scope":"run","collector":true,"roundsMax":"policy.max_plan_revs","params":{"max_tasks":1}},
            {"name":"work","kind":"agent_step","phase":"executing","scope":"run","collector":true,"roundsMax":"policy.review_rounds_max","params":{"workspace":"integration","prompt_ref":"prompts/work.md"}},
            {"name":"test_first","kind":"test_first","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"verify","kind":"verify","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"review","kind":"review","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{"min_approvals":2}},
            {"name":"spec_check","kind":"spec_check","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"pr"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"plan","edgeClass":"forward","collector":null,"generated":false},
            {"from":"plan","key":"validated","to":"work","edgeClass":"forward","collector":null,"generated":false},
            {"from":"work","key":"exited","to":"test_first","edgeClass":"forward","collector":null,"generated":false},
            {"from":"test_first","key":"green","to":"verify","edgeClass":"forward","collector":null,"generated":false},
            {"from":"test_first","key":"missing","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"verify","key":"green","to":"review","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify","key":"fail","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"verify","key":"error","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review","key":"approve","to":"spec_check","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review","key":"request-changes","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"spec_check","key":"met","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"spec_check","key":"unmet","to":"plan","edgeClass":"rework","collector":"plan","generated":false}
        ]"#,
    },
    BuiltinSeed {
        id: "refactor",
        label: "리팩터링",
        summary: "기존 테스트 계약을 유지하면서 구조를 개선하고 자동 검증·코드 리뷰를 거쳐 PR로 완료합니다.",
        disposition: "pr",
        cloneable: true,
        yaml: concat!(
            "id: refactor\n",
            "version: 1\n",
            "kind: graph\n",
            "description: refactoring run — spec, one-task plan, work, controller contract check (base and HEAD on the same tests), verify, two reviewers, spec check, done\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:       {kind: spec, phase: spec_pending}\n",
            "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}\n",
            "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  contract:   {kind: contract, phase: verifying}\n",
            "  verify:     {kind: verify, phase: verifying, scope: run}\n",
            "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  done:       {kind: done, disposition: pr}\n",
            "routes:\n",
            "  spec:       {baselined: plan}\n",
            "  plan:       {validated: work}\n",
            "  work:       {exited: contract}\n",
            "  contract:   {held: verify, broken: work, base_red: '@blocked'}\n",
            "  verify:     {green: review, fail: work, error: '@blocked'}\n",
            "  review:     {approve: spec_check, request-changes: work}\n",
            "  spec_check: {met: done, unmet: plan}\n",
        ),
        clone_yaml: None,
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"plan","kind":"plan","phase":"planned","scope":"run","collector":true,"roundsMax":"policy.max_plan_revs","params":{"max_tasks":1}},
            {"name":"work","kind":"agent_step","phase":"executing","scope":"run","collector":true,"roundsMax":"policy.review_rounds_max","params":{"workspace":"integration","prompt_ref":"prompts/work.md"}},
            {"name":"contract","kind":"contract","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"verify","kind":"verify","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"review","kind":"review","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{"min_approvals":2}},
            {"name":"spec_check","kind":"spec_check","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"pr"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"plan","edgeClass":"forward","collector":null,"generated":false},
            {"from":"plan","key":"validated","to":"work","edgeClass":"forward","collector":null,"generated":false},
            {"from":"work","key":"exited","to":"contract","edgeClass":"forward","collector":null,"generated":false},
            {"from":"contract","key":"held","to":"verify","edgeClass":"forward","collector":null,"generated":false},
            {"from":"contract","key":"broken","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"contract","key":"base_red","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify","key":"green","to":"review","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify","key":"fail","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"verify","key":"error","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review","key":"approve","to":"spec_check","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review","key":"request-changes","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"spec_check","key":"met","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"spec_check","key":"unmet","to":"plan","edgeClass":"rework","collector":"plan","generated":false}
        ]"#,
    },
    BuiltinSeed {
        id: "figure-out",
        label: "조사 보고서",
        summary: "코드 변경 없이 문제를 조사해 보고서를 작성하고, 내용 확인·승인으로 완료합니다.",
        disposition: "report",
        cloneable: true,
        yaml: concat!(
            "id: figure-out\n",
            "version: 1\n",
            "kind: graph\n",
            "description: investigation run — spec (the question), explore, controller report check (report-only commit, form), a person's decision, done as a report\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:     {kind: spec, phase: spec_pending}\n",
            "  explore:  {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/explore.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  findings: {kind: findings, phase: verifying}\n",
            "  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}\n",
            "  done:     {kind: done, disposition: report}\n",
            "routes:\n",
            "  spec:     {baselined: explore}\n",
            "  explore:  {exited: findings}\n",
            "  findings: {bound: decide, unbound: explore}\n",
            "  decide:   {approve: done, reject: explore, skipped: '@blocked'}\n",
        ),
        clone_yaml: None,
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"explore","kind":"agent_step","phase":"executing","scope":"run","collector":true,"roundsMax":"policy.review_rounds_max","params":{"workspace":"integration","prompt_ref":"prompts/explore.md"}},
            {"name":"findings","kind":"findings","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"decide","kind":"approval","phase":"deciding","scope":"run","collector":false,"roundsMax":null,"params":{"display":"findings","authorized_by_allowed":["human"],"ci":"block"}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"report"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"explore","edgeClass":"forward","collector":null,"generated":false},
            {"from":"explore","key":"exited","to":"findings","edgeClass":"forward","collector":null,"generated":false},
            {"from":"findings","key":"bound","to":"decide","edgeClass":"forward","collector":null,"generated":false},
            {"from":"findings","key":"unbound","to":"explore","edgeClass":"rework","collector":"explore","generated":false},
            {"from":"decide","key":"approve","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"decide","key":"reject","to":"explore","edgeClass":"rework","collector":"explore","generated":false},
            {"from":"decide","key":"skipped","to":"@blocked","edgeClass":"forward","collector":null,"generated":false}
        ]"#,
    },
    BuiltinSeed {
        id: "doc-stage1",
        label: "문서 작성",
        summary: "코드 변경 없이 문서를 작성·검토하고, 내용 확인·승인으로 완료합니다.",
        disposition: "report",
        cloneable: true,
        yaml: concat!(
            "id: doc-stage1\n",
            "version: 1\n",
            "kind: graph\n",
            "description: non-coding document run — spec, document authoring, controller doc verification (UTF-8, zero placeholders, spec consistency), human approval, done as a report\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:     {kind: spec, phase: spec_pending}\n",
            "  work:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  findings: {kind: findings, phase: verifying}\n",
            "  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}\n",
            "  done:     {kind: done, disposition: report}\n",
            "routes:\n",
            "  spec:     {baselined: work}\n",
            "  work:     {exited: findings}\n",
            "  findings: {bound: decide, unbound: work}\n",
            "  decide:   {approve: done, reject: work, skipped: '@blocked'}\n",
        ),
        clone_yaml: Some(concat!(
            "id: doc-stage1\n",
            "version: 1\n",
            "kind: graph\n",
            "description: non-coding document run — spec, document authoring, controller doc verification (UTF-8, zero placeholders, spec consistency), human approval, done as a report\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:     {kind: spec, phase: spec_pending}\n",
            "  work:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  findings: {kind: findings, phase: verifying, doc_gates: true}\n",
            "  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}\n",
            "  done:     {kind: done, disposition: report}\n",
            "routes:\n",
            "  spec:     {baselined: work}\n",
            "  work:     {exited: findings}\n",
            "  findings: {bound: decide, unbound: work}\n",
            "  decide:   {approve: done, reject: work, skipped: '@blocked'}\n",
        )),
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"work","kind":"agent_step","phase":"executing","scope":"run","collector":true,"roundsMax":"policy.review_rounds_max","params":{"workspace":"integration","prompt_ref":"prompts/work.md"}},
            {"name":"findings","kind":"findings","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"decide","kind":"approval","phase":"deciding","scope":"run","collector":false,"roundsMax":null,"params":{"display":"findings","authorized_by_allowed":["human"],"ci":"block"}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"report"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"work","edgeClass":"forward","collector":null,"generated":false},
            {"from":"work","key":"exited","to":"findings","edgeClass":"forward","collector":null,"generated":false},
            {"from":"findings","key":"bound","to":"decide","edgeClass":"forward","collector":null,"generated":false},
            {"from":"findings","key":"unbound","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"decide","key":"approve","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"decide","key":"reject","to":"work","edgeClass":"rework","collector":"work","generated":false},
            {"from":"decide","key":"skipped","to":"@blocked","edgeClass":"forward","collector":null,"generated":false}
        ]"#,
    },
    BuiltinSeed {
        id: "parallel",
        label: "병렬 작업",
        summary: "독립된 하위 작업으로 나누어 동시에 실행한 뒤 결과를 통합·검증해 PR로 완료합니다.",
        disposition: "pr",
        cloneable: false,
        yaml: concat!(
            "id: parallel\n",
            "version: 1\n",
            "kind: graph\n",
            "description: fan-out run — spec, a plan of up to two disjoint tasks, one managed worker and task verify per task, controller join and integration, verify of the integrated tree, two reviewers, spec check, done\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:       {kind: spec, phase: spec_pending}\n",
            "  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}\n",
            "  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}\n",
            "  integrate:  {kind: integrate, phase: integrating}\n",
            "  verify_run: {kind: verify, phase: verifying, scope: run}\n",
            "  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  done:       {kind: done, disposition: pr}\n",
            "routes:\n",
            "  spec:       {baselined: plan}\n",
            "  plan:       {validated: fan_out}\n",
            "  fan_out:    {joined: integrate}\n",
            "  integrate:  {merged: verify_run, conflict: fan_out}\n",
            "  verify_run: {green: review_run, fail: '@blocked', error: '@blocked'}\n",
            "  review_run: {approve: spec_check, request-changes: plan}\n",
            "  spec_check: {met: done, unmet: plan}\n",
        ),
        clone_yaml: None,
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"plan","kind":"plan","phase":"planned","scope":"run","collector":true,"roundsMax":"policy.max_plan_revs","params":{"max_tasks":2}},
            {"name":"fan_out","kind":"fan_out","phase":"executing","scope":"run","collector":false,"roundsMax":null,"params":{"each":{"subgraph":"task-verify@1"}}},
            {"name":"integrate","kind":"integrate","phase":"integrating","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"verify_run","kind":"verify","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"review_run","kind":"review","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{"min_approvals":2}},
            {"name":"spec_check","kind":"spec_check","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"pr"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"plan","edgeClass":"forward","collector":null,"generated":false},
            {"from":"plan","key":"validated","to":"fan_out","edgeClass":"forward","collector":null,"generated":false},
            {"from":"fan_out","key":"joined","to":"integrate","edgeClass":"forward","collector":null,"generated":false},
            {"from":"integrate","key":"merged","to":"verify_run","edgeClass":"forward","collector":null,"generated":false},
            {"from":"integrate","key":"conflict","to":"fan_out","edgeClass":"retry","collector":null,"generated":false},
            {"from":"verify_run","key":"green","to":"review_run","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify_run","key":"fail","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify_run","key":"error","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review_run","key":"approve","to":"spec_check","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review_run","key":"request-changes","to":"plan","edgeClass":"rework","collector":"plan","generated":false},
            {"from":"spec_check","key":"met","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"spec_check","key":"unmet","to":"plan","edgeClass":"rework","collector":"plan","generated":false}
        ]"#,
    },
    BuiltinSeed {
        id: "orchestrate",
        label: "조사 후 병렬 조율",
        summary: "먼저 저장소를 조사한 뒤 작업을 나누어 병렬 실행·통합·검증을 거쳐 PR로 완료합니다.",
        disposition: "pr",
        cloneable: false,
        yaml: concat!(
            "id: orchestrate\n",
            "version: 1\n",
            "kind: graph\n",
            "description: orchestrated fan-out run — spec, the orchestrator's report-only survey, controller report check, a plan of up to two disjoint slices with a frozen set, one managed worker and task verify per slice, controller join and integration, verify of the integrated tree (red opens the next round), two reviewers, spec check, done\n",
            "entry: spec\n",
            "nodes:\n",
            "  spec:       {kind: spec, phase: spec_pending}\n",
            "  survey:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/orchestrate-survey.md, collector: true, rounds_max: policy.review_rounds_max}\n",
            "  findings:   {kind: findings, phase: planned}\n",
            "  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}\n",
            "  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}\n",
            "  integrate:  {kind: integrate, phase: integrating}\n",
            "  verify_run: {kind: verify, phase: verifying, scope: run}\n",
            "  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  done:       {kind: done, disposition: pr}\n",
            "routes:\n",
            "  spec:       {baselined: survey}\n",
            "  survey:     {exited: findings}\n",
            "  findings:   {bound: plan, unbound: survey}\n",
            "  plan:       {validated: fan_out}\n",
            "  fan_out:    {joined: integrate}\n",
            "  integrate:  {merged: verify_run, conflict: fan_out}\n",
            "  verify_run: {green: review_run, fail: plan, error: '@blocked'}\n",
            "  review_run: {approve: spec_check, request-changes: plan}\n",
            "  spec_check: {met: done, unmet: plan}\n",
        ),
        clone_yaml: None,
        nodes_json: r#"[
            {"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"survey","kind":"agent_step","phase":"executing","scope":"run","collector":true,"roundsMax":"policy.review_rounds_max","params":{"workspace":"integration","prompt_ref":"prompts/orchestrate-survey.md"}},
            {"name":"findings","kind":"findings","phase":"planned","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"plan","kind":"plan","phase":"planned","scope":"run","collector":true,"roundsMax":"policy.max_plan_revs","params":{"max_tasks":2}},
            {"name":"fan_out","kind":"fan_out","phase":"executing","scope":"run","collector":false,"roundsMax":null,"params":{"each":{"subgraph":"task-verify@1"}}},
            {"name":"integrate","kind":"integrate","phase":"integrating","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"verify_run","kind":"verify","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"review_run","kind":"review","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{"min_approvals":2}},
            {"name":"spec_check","kind":"spec_check","phase":"verifying","scope":"run","collector":false,"roundsMax":null,"params":{}},
            {"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"roundsMax":null,"params":{"disposition":"pr"}}
        ]"#,
        edges_json: r#"[
            {"from":"spec","key":"baselined","to":"survey","edgeClass":"forward","collector":null,"generated":false},
            {"from":"survey","key":"exited","to":"findings","edgeClass":"forward","collector":null,"generated":false},
            {"from":"findings","key":"bound","to":"plan","edgeClass":"forward","collector":null,"generated":false},
            {"from":"findings","key":"unbound","to":"survey","edgeClass":"rework","collector":"survey","generated":false},
            {"from":"plan","key":"validated","to":"fan_out","edgeClass":"forward","collector":null,"generated":false},
            {"from":"fan_out","key":"joined","to":"integrate","edgeClass":"forward","collector":null,"generated":false},
            {"from":"integrate","key":"merged","to":"verify_run","edgeClass":"forward","collector":null,"generated":false},
            {"from":"integrate","key":"conflict","to":"fan_out","edgeClass":"retry","collector":null,"generated":false},
            {"from":"verify_run","key":"green","to":"review_run","edgeClass":"forward","collector":null,"generated":false},
            {"from":"verify_run","key":"fail","to":"plan","edgeClass":"rework","collector":"plan","generated":false},
            {"from":"verify_run","key":"error","to":"@blocked","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review_run","key":"approve","to":"spec_check","edgeClass":"forward","collector":null,"generated":false},
            {"from":"review_run","key":"request-changes","to":"plan","edgeClass":"rework","collector":"plan","generated":false},
            {"from":"spec_check","key":"met","to":"done","edgeClass":"forward","collector":null,"generated":false},
            {"from":"spec_check","key":"unmet","to":"plan","edgeClass":"rework","collector":"plan","generated":false}
        ]"#,
    },
];

/// Handles `/api/af/compositions*` workflow list, detail, validation, save, delete, and model resolution endpoints.
pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &AfHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/af/compositions" && *method == Method::GET {
        let b1 = ctx.as_batch1();
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let project_id = q.get("project").map(String::as_str).unwrap_or("");
        if scope.is_restricted() {
            let pid_check = project_id.to_string();
            let allowed = run_db(ctx.db, move |db| {
                let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                Ok(scope.allows(Some(&pid_check), &aliases))
            })
            .await
            .unwrap_or(false);
            if !allowed {
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "compositions": [] }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        }
        return Some(handle_list(project_id, ctx).await);
    }

    if path == "/af/compositions/check" && *method == Method::POST {
        let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        return Some(handle_check(&body, ctx).await);
    }

    if path == "/af/compositions/resolve-models" && *method == Method::POST {
        let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        return Some(handle_resolve_models(&body, ctx));
    }

    if let Some(id) = path.strip_prefix("/af/compositions/") {
        if id.contains('/') {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_composition_id",
                "Invalid composition ID",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return match *method {
            Method::GET => {
                let b1 = ctx.as_batch1();
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let q = parse_query_map(ctx.raw_query);
                let project_id = q.get("project").map(String::as_str).unwrap_or("");
                if scope.is_restricted() {
                    let pid_check = project_id.to_string();
                    let allowed = run_db(ctx.db, move |db| {
                        let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                        Ok(scope.allows(Some(&pid_check), &aliases))
                    })
                    .await
                    .unwrap_or(false);
                    if !allowed {
                        return Some(comp_error(
                            StatusCode::NOT_FOUND,
                            "composition_not_found",
                            &format!("Composition not found: {id}"),
                            ctx,
                        ));
                    }
                }
                Some(handle_get(project_id, id, ctx).await)
            }
            Method::PUT => {
                let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                Some(handle_put(id, &body, ctx).await)
            }
            Method::DELETE => {
                let q = parse_query_map(ctx.raw_query);
                let project_id = q.get("project").map(String::as_str).unwrap_or("");
                let query_expected_sha = q.get("expectedSha256").map(String::as_str);
                Some(handle_delete(project_id, id, query_expected_sha, ctx).await)
            }
            _ => None,
        };
    }

    None
}

fn is_valid_project_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn is_valid_composition_slug(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn is_builtin_id(id: &str) -> bool {
    BUILTIN_IDS.contains(&id)
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn comp_error(
    status: StatusCode,
    code: &str,
    message: &str,
    ctx: &AfHttpContext<'_>,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, ctx.csp_host, ctx.skip_csp)
}

pub(super) async fn resolve_project_root(
    raw_project_id: &str,
    ctx: &AfHttpContext<'_>,
) -> Result<(String, PathBuf), Box<Response<Full<Bytes>>>> {
    let project_id = raw_project_id.trim();
    if !is_valid_project_id(project_id) {
        return Err(Box::new(comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Valid project ID is required",
            ctx,
        )));
    }
    find_project(ctx.db, ctx.data_dir, project_id)
        .await
        .map_err(|err| {
            Box::new(crate::batch1_context::db_error_response(
                err,
                &ctx.as_batch1(),
            ))
        })
}

pub(crate) async fn find_project(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: &str,
) -> Result<(String, PathBuf), DbError> {
    let project_id = project_id.to_string();
    let reader = ProjectionReader::for_data_dir(data_dir);
    run_db(db, move |db| {
        let ambiguous = || DbError::Conflict {
            code: "ambiguous_project",
            message: format!("Multiple projects match: {project_id}"),
        };
        let mut matches = db.list_projects(true)?.into_iter().filter(|p| {
            p.id == project_id || (p.archived_at.is_none() && p.matches_slug(&project_id))
        });
        let desk = matches.next();
        if matches.next().is_some() {
            return Err(ambiguous());
        }
        let desk_path = desk.as_ref().map(|p| p.path.as_str());
        let desk_id = desk.as_ref().map(|p| p.id.as_str());
        let canon = desk_path.and_then(|path| fs::canonicalize(path).ok());
        let mut target = None;
        if let Some(conn) = reader.open_readonly()
            && let Ok(mut stmt) = conn.prepare(
                "SELECT id, path FROM projects
                 WHERE id IN (?1, ?2) OR path IN (?3, ?4) LIMIT 2",
            )
        {
            let mut rows = stmt.query((
                &project_id,
                desk_id,
                desk_path,
                canon.as_deref().and_then(Path::to_str),
            ))?;
            if let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let path: String = row.get(1)?;
                if rows.next()?.is_some()
                    || (desk_path.is_some()
                        && desk_path != Some(path.as_str())
                        && fs::canonicalize(&path).ok() != canon)
                {
                    return Err(ambiguous());
                }
                target = Some((id, path));
            }
        }
        let (id, path) = target
            .or_else(|| desk.map(|p| (p.id, p.path)))
            .ok_or_else(|| DbError::NotFound {
                code: "project_not_found",
                message: format!("Project not found: {project_id}"),
            })?;
        let root = canon
            .or_else(|| fs::canonicalize(&path).ok())
            .filter(|root| root.is_dir())
            .ok_or_else(|| DbError::NotFound {
                code: "project_not_found",
                message: format!("Project directory does not exist: {path}"),
            })?;
        if !is_valid_project_id(&id) {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Valid project ID is required".to_string(),
            });
        }
        Ok((id, root))
    })
    .await
}

fn read_kit_from_disk(project_root: &Path) -> Option<Value> {
    let kit_path = project_root
        .join(".git")
        .join("agent-flow")
        .join("kit")
        .join("kit.json");
    let raw = fs::read_to_string(kit_path).ok()?;
    let val = serde_json::from_str::<Value>(&raw).ok()?;
    val.is_object().then_some(val)
}

fn is_live_run_row(run: &Value) -> bool {
    if let Some(desired) = run.get("desired").and_then(Value::as_str) {
        return desired != "done" && desired != "aborted";
    }
    if let Some(card_state) = run.get("card_state").and_then(Value::as_str) {
        return !matches!(card_state, "DONE" | "MERGED" | "CANCELLED");
    }
    false
}

fn read_kit_and_active_runs(
    data_dir: &Path,
    project_id: &str,
    project_root: &Path,
) -> (Value, u32) {
    let reader = ProjectionReader::for_data_dir(data_dir);
    let disk_kit = read_kit_from_disk(project_root);
    let mut projected_kit = Value::Null;
    let mut active_count = 0u32;

    if let Some(conn) = reader.open_readonly() {
        if let Ok(Some(raw)) = conn.query_row(
            "SELECT kit_json FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get::<_, Option<String>>(0),
        ) && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && val.is_object()
        {
            projected_kit = val;
        }
        if let Ok(mut stmt) = conn.prepare("SELECT row_json FROM runs WHERE project = ?1")
            && let Ok(rows) = stmt.query_map([project_id], |r| r.get::<_, String>(0))
        {
            for row_res in rows.flatten() {
                if let Ok(val) = serde_json::from_str::<Value>(&row_res)
                    && is_live_run_row(&val)
                {
                    active_count = active_count.saturating_add(1);
                }
            }
        }
    }

    let kit_val = disk_kit.as_ref().unwrap_or(&projected_kit);
    let kit_obj = kit_val
        .get("kit")
        .filter(|v| v.is_object())
        .unwrap_or(kit_val);
    let version = kit_obj
        .get("version")
        .or_else(|| kit_val.get("version"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let capabilities: Vec<String> = kit_obj
        .get("capabilities")
        .or_else(|| kit_val.get("capabilities"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let supports_custom = capabilities.iter().any(|c| c == CUSTOM_WORKFLOW_CAPABILITY);
    let supports_custom_report = capabilities
        .iter()
        .any(|c| c == CUSTOM_REPORT_WORKFLOW_CAPABILITY);
    let differs = projected_kit
        .pointer("/kit/differs_from_machine")
        .or_else(|| projected_kit.get("differs_from_machine"))
        .and_then(Value::as_bool);

    let kit = json!({
        "version": version,
        "capabilities": capabilities,
        "supportsCustomWorkflows": supports_custom,
        "supportsCustomReportWorkflows": supports_custom_report,
        "differsFromMachine": differs,
    });
    (kit, active_count)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CustomWorkflowSupport {
    pub(crate) pr: bool,
    pub(crate) report: bool,
}

pub(crate) fn custom_workflow_support(
    data_dir: &Path,
    project_id: &str,
    project_root: &Path,
) -> CustomWorkflowSupport {
    let kit = read_kit_and_active_runs(data_dir, project_id, project_root).0;
    CustomWorkflowSupport {
        pr: kit["supportsCustomWorkflows"] == true,
        report: kit["supportsCustomReportWorkflows"] == true,
    }
}

fn summarize_nodes(nodes: &Value) -> Value {
    let Some(arr) = nodes.as_array() else {
        return json!([]);
    };
    let summary: Vec<Value> = arr
        .iter()
        .filter_map(|n| {
            let name = n.get("name")?.as_str()?;
            let kind = n.get("kind")?.as_str()?;
            let collector = n.get("collector").and_then(Value::as_bool).unwrap_or(false);
            Some(json!({
                "name": name,
                "kind": kind,
                "collector": collector,
            }))
        })
        .collect();
    Value::Array(summary)
}

fn build_builtin_item(seed: &BuiltinSeed, has_live_runs: bool) -> Value {
    let nodes: Value = serde_json::from_str(seed.nodes_json).unwrap_or_else(|_| json!([]));
    let edges: Value = serde_json::from_str(seed.edges_json).unwrap_or_else(|_| json!([]));
    let nodes_summary = summarize_nodes(&nodes);
    let mut item = json!({
        "id": seed.id,
        "selector": seed.id,
        "source": "builtin",
        "readOnly": true,
        "cloneable": seed.cloneable,
        "label": seed.label,
        "summary": seed.summary,
        "disposition": seed.disposition,
        "relPath": Value::Null,
        "yaml": seed.yaml,
        "sha256": sha256_lower_hex(seed.yaml.as_bytes()),
        "valid": true,
        "errors": [],
        "nodes": nodes,
        "edges": edges,
        "nodesSummary": nodes_summary,
        "hasActiveRun": has_live_runs,
    });
    if let (Some(clone_yaml), Some(obj)) = (seed.clone_yaml, item.as_object_mut()) {
        obj.insert(
            "cloneYaml".to_string(),
            Value::String(clone_yaml.to_string()),
        );
    }
    item
}

fn is_regular_executable(path: &Path) -> bool {
    let Ok(lstat) = fs::symlink_metadata(path) else {
        return false;
    };
    if lstat.file_type().is_symlink() || !lstat.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        lstat.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn resolve_project_af_executable(project_root: &Path) -> Option<PathBuf> {
    let project_af = project_root.join(".agent-flow").join("bin").join("af");
    if is_regular_executable(&project_af) {
        return Some(project_af);
    }
    let lstat = fs::symlink_metadata(&project_af).ok()?;
    if !lstat.file_type().is_symlink() {
        return None;
    }
    let canonical_root = fs::canonicalize(project_root).ok()?;
    let canonical_target = fs::canonicalize(&project_af).ok()?;
    let kit_bin = canonical_root
        .join(".git")
        .join("agent-flow")
        .join("kit")
        .join("bin");
    let local_bin = canonical_root.join(".agent-flow").join("bin");
    let in_allowed_bin =
        canonical_target.starts_with(&kit_bin) || canonical_target.starts_with(&local_bin);
    if in_allowed_bin && is_regular_executable(&canonical_target) {
        Some(canonical_target)
    } else {
        None
    }
}

fn resolve_af_binary_for_compositions(
    data_dir: &Path,
    project_root: &Path,
) -> Result<PathBuf, AfInvokeError> {
    match resolve_af_executable(data_dir, None) {
        Ok(exe) => return Ok(exe),
        Err(err) if err.code != "tools_lock_missing" => return Err(err),
        Err(_) => {}
    }

    if let Some(project_af) = resolve_project_af_executable(project_root) {
        return Ok(project_af);
    }

    if let Ok(curr_exe) = std::env::current_exe()
        && let Some(exe_dir) = curr_exe.parent()
    {
        let sibling_af = exe_dir.join("af");
        if is_regular_executable(&sibling_af) {
            return Ok(sibling_af);
        }
        if let Some(contents_dir) = exe_dir.parent() {
            let bundled_af = contents_dir.join("Resources").join("bin").join("af");
            if is_regular_executable(&bundled_af) {
                return Ok(bundled_af);
            }
        }
    }

    Err(AfInvokeError {
        code: "tools_lock_missing",
        message: "af executable not found in tools.lock.json, .agent-flow/bin/af, or server bin directory"
            .to_string(),
    })
}

fn sanitize_decl_message(raw: &str, redact_path: &str) -> String {
    let replaced = if redact_path.is_empty() {
        raw.to_string()
    } else {
        raw.replace(redact_path, "composition.yaml")
    };
    let first = replaced
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("af: warning:"))
        .unwrap_or_else(|| replaced.trim());
    if first.is_empty() {
        "Invalid v2 YAML composition".to_string()
    } else {
        first.to_string()
    }
}

fn parse_expanded_nodes(raw: Option<&Value>) -> Option<Value> {
    let arr = raw?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(rec) = item.as_object() else {
            continue;
        };
        let Some(name) = rec
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(kind) = rec
            .get("kind")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let phase = rec.get("phase").and_then(Value::as_str);
        let scope = rec.get("scope").and_then(Value::as_str);
        let collector = rec
            .get("collector")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rounds_max = match rec.get("rounds_max").or_else(|| rec.get("roundsMax")) {
            Some(Value::Number(n)) if n.as_i64().is_some_and(|v| v > 0) => Value::Number(n.clone()),
            Some(Value::String(s)) if !s.is_empty() => Value::String(s.clone()),
            _ => Value::Null,
        };
        let params = rec
            .get("params")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        out.push(json!({
            "name": name,
            "kind": kind,
            "phase": phase,
            "scope": scope,
            "collector": collector,
            "roundsMax": rounds_max,
            "params": params,
        }));
    }
    Some(Value::Array(out))
}

fn parse_expanded_edges(raw: Option<&Value>) -> Option<Value> {
    let arr = raw?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(rec) = item.as_object() else {
            continue;
        };
        let Some(from) = rec
            .get("from")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(key) = rec
            .get("key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(to) = rec
            .get("to")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let edge_class = rec
            .get("class")
            .or_else(|| rec.get("edgeClass"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("forward");
        let collector = rec.get("collector").and_then(Value::as_str);
        let generated = rec
            .get("generated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        out.push(json!({
            "from": from,
            "key": key,
            "to": to,
            "edgeClass": edge_class,
            "collector": collector,
            "generated": generated,
        }));
    }
    Some(Value::Array(out))
}

fn infer_disposition(nodes: Option<&Value>) -> Option<&'static str> {
    let arr = nodes?.as_array()?;
    let done_node = arr
        .iter()
        .find(|n| n.get("kind").and_then(Value::as_str) == Some("done"))?;
    match done_node
        .get("params")
        .and_then(|p| p.get("disposition"))
        .and_then(Value::as_str)
    {
        Some("pr") => Some("pr"),
        Some("report") => Some("report"),
        _ => None,
    }
}

async fn run_decl_check_on_file(
    data_dir: &Path,
    project_root: &Path,
    file_path: &Path,
    fallback_digest: &str,
) -> Result<Value, (StatusCode, &'static str, String)> {
    let af_bin = resolve_af_binary_for_compositions(data_dir, project_root)
        .map_err(|err| (StatusCode::BAD_GATEWAY, err.code, err.message))?;
    let mut cmd = Command::new(&af_bin);
    #[cfg(any(test, feature = "test-support"))]
    crate::af_exec::apply_test_af_exec_env(&mut cmd, Some(data_dir));
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.args(["decl", "check", "composition"])
        .arg(file_path)
        .current_dir(project_root)
        .env_remove("AF_HUMAN_SURFACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn().map_err(|err| {
        (
            StatusCode::BAD_GATEWAY,
            "af_invoke_failed",
            format!("Failed to run {}: {err}", af_bin.display()),
        )
    })?;

    let output = tokio::time::timeout(AF_DECL_CHECK_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| {
            (
                StatusCode::GATEWAY_TIMEOUT,
                "af_check_timeout",
                "Composition validation timed out".to_string(),
            )
        })?
        .map_err(|err| {
            (
                StatusCode::BAD_GATEWAY,
                "af_invoke_failed",
                format!("Failed waiting for af decl check: {err}"),
            )
        })?;

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let redact_path = file_path.display().to_string();
    let code = output.status.code();

    if let Ok(payload) = serde_json::from_str::<Value>(stdout.trim())
        && payload.is_object()
    {
        let raw_errors = payload
            .get("errors")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let errors: Vec<Value> = raw_errors
            .into_iter()
            .filter_map(|mut err_val| {
                let obj = err_val.as_object_mut()?;
                let msg = obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Invalid v2 YAML composition");
                let clean = sanitize_decl_message(msg, &redact_path);
                obj.insert("message".to_string(), Value::String(clean));
                obj.entry("code".to_string())
                    .or_insert_with(|| Value::String("V01".to_string()));
                Some(err_val)
            })
            .collect();

        let expanded = payload.get("expanded").filter(|v| v.is_object());
        let nodes = parse_expanded_nodes(expanded.and_then(|e| e.get("nodes")));
        let edges = parse_expanded_edges(expanded.and_then(|e| e.get("edges")));
        let disposition = infer_disposition(nodes.as_ref());
        let ok = payload.get("ok").and_then(Value::as_bool) == Some(true)
            && code == Some(0)
            && errors.is_empty();
        let digest = payload
            .get("digest")
            .and_then(Value::as_str)
            .filter(|s| is_sha256_hex(s))
            .unwrap_or(fallback_digest);

        let mut out = serde_json::Map::new();
        out.insert("ok".to_string(), Value::Bool(ok));
        out.insert("digest".to_string(), Value::String(digest.to_string()));
        if let Some(de) = payload
            .get("digest_expanded")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            out.insert("digestExpanded".to_string(), Value::String(de.to_string()));
        }
        if let Some(fb) = payload.get("fuel_bound").and_then(Value::as_u64) {
            out.insert("fuelBound".to_string(), json!(fb));
        }
        if let Some(entry) = expanded
            .and_then(|e| e.get("entry"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            out.insert("entry".to_string(), Value::String(entry.to_string()));
        }
        if let Some(gid) = expanded
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            out.insert("graphId".to_string(), Value::String(gid.to_string()));
        }
        if let Some(ver) = expanded
            .and_then(|e| e.get("version"))
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
        {
            out.insert("version".to_string(), json!(ver));
        }
        if let Some(disp) = disposition {
            out.insert("disposition".to_string(), Value::String(disp.to_string()));
        }
        out.insert("errors".to_string(), Value::Array(errors));
        if let Some(n) = nodes {
            out.insert("nodes".to_string(), n);
        }
        if let Some(e) = edges {
            out.insert("edges".to_string(), e);
        }
        return Ok(Value::Object(out));
    }

    if code == Some(2) {
        let msg = if stderr.trim().is_empty() {
            &stdout
        } else {
            &stderr
        };
        return Ok(json!({
            "ok": false,
            "digest": fallback_digest,
            "errors": [{
                "code": "V01",
                "message": sanitize_decl_message(msg, &redact_path),
            }],
        }));
    }

    let detail = if !stderr.trim().is_empty() {
        stderr
    } else if !stdout.trim().is_empty() {
        stdout
    } else {
        format!("af decl check failed with exit code {code:?}")
    };
    Err((
        StatusCode::BAD_GATEWAY,
        "af_check_failed",
        sanitize_decl_message(&detail, &redact_path),
    ))
}

fn check_dir_not_symlink(dir_path: &Path) -> Result<bool, (&'static str, String)> {
    match fs::symlink_metadata(dir_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err((
                    "symlink_rejected",
                    "Symbolic link or non-directory component under .agent-flow/compositions is not allowed"
                        .to_string(),
                ));
            }
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err((
            "io_error",
            format!("Failed to stat {}: {err}", dir_path.display()),
        )),
    }
}

fn assert_contained_compositions_dir(
    real_project_root: &Path,
    comp_dir: &Path,
) -> Result<(), (&'static str, String)> {
    let resolved = fs::canonicalize(comp_dir).map_err(|err| {
        (
            "symlink_rejected",
            format!("Failed to resolve compositions directory: {err}"),
        )
    })?;
    let expected = real_project_root.join(".agent-flow").join("compositions");
    if resolved != expected || !resolved.starts_with(real_project_root) {
        return Err((
            "symlink_rejected",
            "Composition path resolves outside the project repository".to_string(),
        ));
    }
    Ok(())
}

fn build_custom_summary(nodes: Option<&Value>, disposition: Option<&str>) -> String {
    let count = nodes.and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    if count == 0 {
        return "이 저장소에 저장된 사용자 정의 작업 흐름".to_string();
    }
    let suffix = if disposition == Some("report") {
        "보고서 완료"
    } else {
        "PR 완료"
    };
    format!("{count}단계 사용자 정의 작업 흐름 ({suffix})")
}

enum CustomItem {
    Checked(Value),
    Unchecked { item: Value, reason: String },
}

impl CustomItem {
    fn into_item(self) -> Value {
        match self {
            Self::Checked(item) | Self::Unchecked { item, .. } => item,
        }
    }
}

async fn read_custom_item(
    data_dir: &Path,
    real_project_root: &Path,
    id: &str,
    has_live_runs: bool,
) -> std::io::Result<CustomItem> {
    let rel_path = format!(".agent-flow/compositions/{id}.yaml");
    let abs_path = real_project_root
        .join(".agent-flow")
        .join("compositions")
        .join(format!("{id}.yaml"));
    let meta = fs::symlink_metadata(&abs_path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(CustomItem::Checked(json!({
            "id": id,
            "selector": rel_path,
            "source": "custom",
            "readOnly": false,
            "cloneable": false,
            "label": id,
            "summary": "유효하지 않은 작업 흐름 파일",
            "relPath": rel_path,
            "yaml": Value::Null,
            "sha256": Value::Null,
            "valid": false,
            "errors": [{
                "code": "V01",
                "message": "Symbolic links and non-regular files are not supported",
            }],
            "hasActiveRun": has_live_runs,
        })));
    }
    if meta.len() > AF_COMPOSITION_MAX_BYTES as u64 {
        return Ok(CustomItem::Checked(json!({
            "id": id,
            "selector": rel_path,
            "source": "custom",
            "readOnly": false,
            "cloneable": false,
            "label": id,
            "summary": "크기 제한을 초과한 작업 흐름 파일",
            "relPath": rel_path,
            "yaml": Value::Null,
            "sha256": Value::Null,
            "valid": false,
            "errors": [{
                "code": "V01",
                "message": format!("Composition file exceeds maximum size of {AF_COMPOSITION_MAX_BYTES} bytes"),
            }],
            "hasActiveRun": has_live_runs,
        })));
    }

    let yaml = fs::read_to_string(&abs_path)?;
    let digest = sha256_lower_hex(yaml.as_bytes());
    let check_res = run_decl_check_on_file(data_dir, real_project_root, &abs_path, &digest).await;
    match check_res {
        Ok(check) => {
            let valid = check.get("ok").and_then(Value::as_bool) == Some(true);
            let disposition = check.get("disposition").and_then(Value::as_str);
            let nodes = check.get("nodes").cloned();
            let edges = check.get("edges").cloned();
            let nodes_summary = nodes.as_ref().map(summarize_nodes);
            let errors = check.get("errors").cloned().unwrap_or_else(|| json!([]));
            let mut obj = serde_json::Map::new();
            obj.insert("id".to_string(), Value::String(id.to_string()));
            obj.insert("selector".to_string(), Value::String(rel_path.clone()));
            obj.insert("source".to_string(), Value::String("custom".to_string()));
            obj.insert("readOnly".to_string(), Value::Bool(false));
            obj.insert("cloneable".to_string(), Value::Bool(valid));
            obj.insert("label".to_string(), Value::String(id.to_string()));
            obj.insert(
                "summary".to_string(),
                Value::String(build_custom_summary(nodes.as_ref(), disposition)),
            );
            if let Some(disp) = disposition {
                obj.insert("disposition".to_string(), Value::String(disp.to_string()));
            }
            obj.insert("relPath".to_string(), Value::String(rel_path));
            obj.insert("yaml".to_string(), Value::String(yaml));
            obj.insert("sha256".to_string(), Value::String(digest));
            obj.insert("valid".to_string(), Value::Bool(valid));
            if let Some(de) = check.get("digestExpanded") {
                obj.insert("digestExpanded".to_string(), de.clone());
            }
            if let Some(fb) = check.get("fuelBound") {
                obj.insert("fuelBound".to_string(), fb.clone());
            }
            obj.insert("errors".to_string(), errors);
            if let Some(n) = nodes {
                obj.insert("nodes".to_string(), n);
            }
            if let Some(e) = edges {
                obj.insert("edges".to_string(), e);
            }
            if let Some(ns) = nodes_summary {
                obj.insert("nodesSummary".to_string(), ns);
            }
            obj.insert("hasActiveRun".to_string(), Value::Bool(has_live_runs));
            Ok(CustomItem::Checked(Value::Object(obj)))
        }
        Err((_, _, reason)) => Ok(CustomItem::Unchecked {
            item: json!({
                "id": id,
                "selector": rel_path,
                "source": "custom",
                "readOnly": false,
                "cloneable": false,
                "label": id,
                "summary": "유효하지 않은 작업 흐름 파일",
                "relPath": rel_path,
                "yaml": yaml,
                "sha256": digest,
                "valid": false,
                "errors": [{
                    "code": "V01",
                    "message": reason.as_str(),
                }],
                "hasActiveRun": has_live_runs,
            }),
            reason,
        }),
    }
}

fn custom_compositions_dir(
    real_project_root: &Path,
) -> Result<Option<PathBuf>, (&'static str, String)> {
    let af_dir = real_project_root.join(".agent-flow");
    let comp_dir = af_dir.join("compositions");
    if !check_dir_not_symlink(&af_dir)? || !check_dir_not_symlink(&comp_dir)? {
        return Ok(None);
    }
    assert_contained_compositions_dir(real_project_root, &comp_dir)?;
    Ok(Some(comp_dir))
}

const OPT_IN_COMPOSITIONS: &[(&str, u64)] =
    &[("parallel", 1), ("orchestrate", 1), ("doc-stage1", 1)];

pub(crate) fn builtin_composition_version(id: &str) -> Option<u64> {
    let seed = BUILTIN_SEEDS.iter().find(|seed| seed.id == id)?;
    Some(
        seed.yaml
            .lines()
            .find_map(|line| line.strip_prefix("version:").map(str::trim))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1),
    )
}

pub(crate) fn is_builtin_composition_version(id: &str, version: u64) -> bool {
    builtin_composition_version(id) == Some(version)
}

pub(crate) fn is_default_startable_team_pin(id: &str, version: u64) -> bool {
    is_builtin_composition_version(id, version) && !OPT_IN_COMPOSITIONS.contains(&(id, version))
}

pub(crate) fn builtin_pin_catalog() -> super::team_pin::BuiltinPinCatalog {
    super::team_pin::BuiltinPinCatalog {
        is_builtin: is_builtin_composition_version,
        is_default_startable: is_default_startable_team_pin,
    }
}

pub(crate) fn read_team_pin(project_root: &Path) -> super::team_pin::TeamCompositionPin {
    super::team_pin::read_team_composition_pin(project_root)
}

pub(crate) async fn list_items(
    data_dir: &Path,
    real_project_root: &Path,
    has_live_runs: bool,
) -> Result<(Vec<Value>, Vec<Value>), (&'static str, String)> {
    let builtins = BUILTIN_SEEDS
        .iter()
        .map(|seed| build_builtin_item(seed, has_live_runs))
        .collect();
    let mut customs = Vec::new();
    if let Some(comp_dir) = custom_compositions_dir(real_project_root)?
        && let Ok(rd) = fs::read_dir(&comp_dir)
    {
        let mut ids: Vec<String> = rd
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let slug = name.strip_suffix(".yaml")?;
                if is_valid_composition_slug(slug) && !is_builtin_id(slug) {
                    Some(slug.to_string())
                } else {
                    None
                }
            })
            .collect();
        ids.sort();
        for id in ids {
            if let Ok(item) =
                read_custom_item(data_dir, real_project_root, &id, has_live_runs).await
            {
                customs.push(item.into_item());
            }
        }
    }
    Ok((builtins, customs))
}

pub(crate) async fn find_item(
    data_dir: &Path,
    real_project_root: &Path,
    selector: &str,
) -> Result<Option<Value>, (&'static str, String)> {
    if let Some(seed) = BUILTIN_SEEDS.iter().find(|seed| seed.id == selector) {
        return Ok(Some(build_builtin_item(seed, false)));
    }
    let Some(id) = selector
        .strip_prefix(".agent-flow/compositions/")
        .and_then(|name| name.strip_suffix(".yaml"))
        .filter(|id| is_valid_composition_slug(id) && !is_builtin_id(id))
    else {
        return Ok(None);
    };
    if custom_compositions_dir(real_project_root)?.is_none() {
        return Ok(None);
    }
    match read_custom_item(data_dir, real_project_root, id, false).await {
        Ok(CustomItem::Checked(item)) => Ok(Some(item)),
        Ok(CustomItem::Unchecked { reason, .. }) => Err(("check_unavailable", reason)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(("read_failed", format!("Failed to read composition: {err}"))),
    }
}

async fn handle_list(project_id: &str, ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let (pid, real_root) = match resolve_project_root(project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let (kit, active_run_count) = read_kit_and_active_runs(ctx.data_dir, &pid, &real_root);
    let has_live_runs = active_run_count > 0;
    let (mut builtins, mut customs) =
        match list_items(ctx.data_dir, &real_root, has_live_runs).await {
            Ok(items) => items,
            Err((code, msg)) => return comp_error(StatusCode::BAD_REQUEST, code, &msg, ctx),
        };
    let team_pin = read_team_pin(&real_root);
    let catalog = builtin_pin_catalog();
    for item in builtins.iter_mut().chain(customs.iter_mut()) {
        team_pin.annotate_item(item, catalog);
    }
    let pinned_composition = team_pin.to_json(catalog);

    json_response_opts(
        StatusCode::OK,
        &json!({
            "project": pid,
            "kit": kit,
            "hasLiveRuns": has_live_runs,
            "activeRunCount": active_run_count,
            "pinnedComposition": pinned_composition,
            "builtins": builtins,
            "customs": customs,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_get(project_id: &str, id: &str, ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    if !is_valid_composition_slug(id) {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_composition_id",
            &format!("Invalid composition ID: {id}"),
            ctx,
        );
    }
    let (pid, real_root) = match resolve_project_root(project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let (kit, active_run_count) = read_kit_and_active_runs(ctx.data_dir, &pid, &real_root);
    let has_live_runs = active_run_count > 0;

    let team_pin = read_team_pin(&real_root);
    let catalog = builtin_pin_catalog();
    let pinned_composition = team_pin.to_json(catalog);

    if let Some(seed) = BUILTIN_SEEDS.iter().find(|s| s.id == id) {
        let mut item = build_builtin_item(seed, has_live_runs);
        team_pin.annotate_item(&mut item, catalog);
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "project": pid,
                "kit": kit,
                "hasLiveRuns": has_live_runs,
                "activeRunCount": active_run_count,
                "pinnedComposition": pinned_composition,
                "item": item,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    match custom_compositions_dir(&real_root) {
        Ok(Some(_)) => {}
        Ok(None) => {
            return comp_error(
                StatusCode::NOT_FOUND,
                "composition_not_found",
                &format!("Composition not found: {id}"),
                ctx,
            );
        }
        Err((code, msg)) => return comp_error(StatusCode::BAD_REQUEST, code, &msg, ctx),
    }

    match read_custom_item(ctx.data_dir, &real_root, id, has_live_runs).await {
        Ok(item) => {
            let mut item = item.into_item();
            team_pin.annotate_item(&mut item, catalog);
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "project": pid,
                    "kit": kit,
                    "hasLiveRuns": has_live_runs,
                    "activeRunCount": active_run_count,
                    "pinnedComposition": pinned_composition,
                    "item": item,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => comp_error(
            StatusCode::NOT_FOUND,
            "composition_not_found",
            &format!("Composition not found: {id}"),
            ctx,
        ),
        Err(err) => comp_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "read_failed",
            &format!("Failed to read composition: {err}"),
            ctx,
        ),
    }
}

fn validate_yaml_payload(yaml: &str) -> Result<(), (StatusCode, &'static str, String)> {
    if yaml.len() > AF_COMPOSITION_MAX_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "composition_too_large",
            format!("Composition YAML exceeds maximum size of {AF_COMPOSITION_MAX_BYTES} bytes"),
        ));
    }
    if yaml.trim().is_empty() || yaml.contains('\0') {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_composition_yaml",
            "Composition YAML content is required".to_string(),
        ));
    }
    Ok(())
}

async fn check_yaml_via_temp_file(
    data_dir: &Path,
    real_project_root: &Path,
    yaml: &str,
) -> Result<Value, (StatusCode, &'static str, String)> {
    let digest = sha256_lower_hex(yaml.as_bytes());
    let seq = COMP_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!("af-comp-check-{}-{seq}", std::process::id()));
    fs::create_dir_all(&tmp_dir).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            format!("Failed to create temp directory: {err}"),
        )
    })?;
    let tmp_file = tmp_dir.join("draft.yaml");

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let write_res = options
        .open(&tmp_file)
        .and_then(|mut f| f.write_all(yaml.as_bytes()));
    if let Err(err) = write_res {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            format!("Failed to write temp YAML: {err}"),
        ));
    }

    let check_res = run_decl_check_on_file(data_dir, real_project_root, &tmp_file, &digest).await;
    let _ = fs::remove_dir_all(&tmp_dir);
    check_res
}

async fn handle_check(body: &Value, ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let Some(project_raw) = body.get("project").and_then(Value::as_str) else {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'project' is required",
            ctx,
        );
    };
    let Some(yaml) = body.get("yaml").and_then(Value::as_str) else {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_composition_yaml",
            "Field 'yaml' is required",
            ctx,
        );
    };
    if let Err((status, code, msg)) = validate_yaml_payload(yaml) {
        return comp_error(status, code, &msg, ctx);
    }
    let (_, real_root) = match resolve_project_root(project_raw, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    match check_yaml_via_temp_file(ctx.data_dir, &real_root, yaml).await {
        Ok(res) => json_response_opts(StatusCode::OK, &res, ctx.csp_host, ctx.skip_csp),
        Err((status, code, msg)) => comp_error(status, code, &msg, ctx),
    }
}

#[derive(Clone, Copy)]
enum ExpectedSha256<'a> {
    Any,
    Absent,
    Match(&'a str),
}

fn composition_lock_key(real_root: &Path, id: &str) -> String {
    format!("{}\0{id}", real_root.display())
}

fn parse_put_expected_sha256<'a>(
    body: &'a Value,
    ctx: &AfHttpContext<'_>,
) -> Result<ExpectedSha256<'a>, Box<Response<Full<Bytes>>>> {
    match body.get("expectedSha256") {
        None => Ok(ExpectedSha256::Any),
        Some(Value::Null) => Ok(ExpectedSha256::Absent),
        Some(Value::String(exp)) => Ok(ExpectedSha256::Match(exp.as_str())),
        Some(_) => Err(Box::new(comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'expectedSha256' must be a sha256 string or null",
            ctx,
        ))),
    }
}

fn parse_delete_expected_sha256(
    query_expected: Option<&str>,
    ctx: &AfHttpContext<'_>,
) -> Result<Option<String>, Box<Response<Full<Bytes>>>> {
    let query_val = match query_expected {
        None => None,
        Some(raw) if raw.trim().is_empty() => {
            return Err(Box::new(comp_error(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Query parameter 'expectedSha256' must be a non-empty sha256 string",
                ctx,
            )));
        }
        Some(raw) => Some(raw.trim().to_string()),
    };
    let body_val = if ctx.body.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        let body = parse_json_body_or_empty_obj_opts(ctx.body, ctx.csp_host, ctx.skip_csp)?;
        if !body.is_object() {
            return Err(Box::new(comp_error(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Request body must be a JSON object",
                ctx,
            )));
        }
        match body.get("expectedSha256") {
            None => None,
            Some(Value::String(exp)) if !exp.trim().is_empty() => Some(exp.trim().to_string()),
            Some(_) => {
                return Err(Box::new(comp_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Field 'expectedSha256' must be a non-empty sha256 string",
                    ctx,
                )));
            }
        }
    };
    match (query_val, body_val) {
        (Some(q), Some(b)) if q != b => Err(Box::new(comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Conflicting 'expectedSha256' values in query and body",
            ctx,
        ))),
        (Some(q), _) => Ok(Some(q)),
        (None, Some(b)) => Ok(Some(b)),
        (None, None) => Ok(None),
    }
}

type TargetCompositionState = (PathBuf, PathBuf, Option<String>);

fn read_target_sha256(
    real_root: &Path,
    id: &str,
    ctx: &AfHttpContext<'_>,
) -> Result<TargetCompositionState, Box<Response<Full<Bytes>>>> {
    let af_dir = real_root.join(".agent-flow");
    if let Err((code, msg)) = check_dir_not_symlink(&af_dir) {
        return Err(Box::new(comp_error(
            StatusCode::BAD_REQUEST,
            code,
            &msg,
            ctx,
        )));
    }
    let comp_dir = af_dir.join("compositions");
    let comp_exists = match check_dir_not_symlink(&comp_dir) {
        Ok(b) => b,
        Err((code, msg)) => {
            return Err(Box::new(comp_error(
                StatusCode::BAD_REQUEST,
                code,
                &msg,
                ctx,
            )));
        }
    };
    let target_path = comp_dir.join(format!("{id}.yaml"));
    let mut current_sha256: Option<String> = None;
    if comp_exists {
        if let Err((code, msg)) = assert_contained_compositions_dir(real_root, &comp_dir) {
            return Err(Box::new(comp_error(
                StatusCode::BAD_REQUEST,
                code,
                &msg,
                ctx,
            )));
        }
        match fs::symlink_metadata(&target_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(Box::new(comp_error(
                        StatusCode::BAD_REQUEST,
                        "symlink_rejected",
                        "Target composition path is a symbolic link or non-regular file",
                        ctx,
                    )));
                }
                match fs::read(&target_path) {
                    Ok(bytes) => current_sha256 = Some(sha256_lower_hex(&bytes)),
                    Err(err) => {
                        return Err(Box::new(comp_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "read_failed",
                            &format!("Failed to read existing composition: {err}"),
                            ctx,
                        )));
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(Box::new(comp_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "read_failed",
                    &format!("Failed to stat target composition: {err}"),
                    ctx,
                )));
            }
        }
    }
    Ok((comp_dir, target_path, current_sha256))
}

fn sha256_file_lower_hex(path: &Path) -> std::io::Result<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16_384];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(HEX[(byte >> 4) as usize] as char);
        hex.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(hex)
}

fn check_expected_sha256(
    id: &str,
    expected: ExpectedSha256<'_>,
    current_sha256: Option<&str>,
    ctx: &AfHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let conflict = match expected {
        ExpectedSha256::Any => false,
        ExpectedSha256::Absent => current_sha256.is_some(),
        ExpectedSha256::Match(exp) => current_sha256 != Some(exp),
    };
    if !conflict {
        return None;
    }
    let msg = match expected {
        ExpectedSha256::Absent => format!("Composition \"{id}\" already exists on disk"),
        ExpectedSha256::Match(_) | ExpectedSha256::Any => {
            format!("Composition \"{id}\" was modified externally on disk")
        }
    };
    Some(json_response_opts(
        StatusCode::CONFLICT,
        &json!({
            "error": {
                "code": "composition_conflict",
                "message": msg,
            },
            "currentSha256": current_sha256,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

async fn handle_put(id: &str, body: &Value, ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    if is_builtin_id(id) {
        return comp_error(
            StatusCode::FORBIDDEN,
            "builtin_composition_readonly",
            &format!("Built-in composition \"{id}\" is read-only"),
            ctx,
        );
    }
    if !is_valid_composition_slug(id) {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_composition_id",
            &format!("Invalid custom composition ID: {id}"),
            ctx,
        );
    }
    let Some(project_raw) = body.get("project").and_then(Value::as_str) else {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'project' is required",
            ctx,
        );
    };
    let Some(yaml) = body.get("yaml").and_then(Value::as_str) else {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_composition_yaml",
            "Field 'yaml' is required",
            ctx,
        );
    };
    if let Err((status, code, msg)) = validate_yaml_payload(yaml) {
        return comp_error(status, code, &msg, ctx);
    }

    let (pid, real_root) = match resolve_project_root(project_raw, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };

    let (_, _, initial_sha256) = match read_target_sha256(&real_root, id, ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let expected = match parse_put_expected_sha256(body, ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if let Some(resp) = check_expected_sha256(id, expected, initial_sha256.as_deref(), ctx) {
        return resp;
    }

    let check = match check_yaml_via_temp_file(ctx.data_dir, &real_root, yaml).await {
        Ok(v) => v,
        Err((status, code, msg)) => return comp_error(status, code, &msg, ctx),
    };
    if check.get("ok").and_then(Value::as_bool) != Some(true) {
        let errors = check.get("errors").cloned().unwrap_or_else(|| json!([]));
        let first_msg = errors
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("Composition validation failed");
        return json_response_opts(
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!({
                "error": {
                    "code": "composition_invalid",
                    "message": first_msg,
                    "errors": errors,
                },
                "check": check,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let comp_lock = ctx.composition_lock(&composition_lock_key(&real_root, id));
    let comp_guard = comp_lock.lock().await;

    let (comp_dir, target_path, current_sha256) = match read_target_sha256(&real_root, id, ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if let Some(resp) = check_expected_sha256(id, expected, current_sha256.as_deref(), ctx) {
        return resp;
    }

    if let Err(err) = fs::create_dir_all(&comp_dir) {
        return comp_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            &format!("Failed to create compositions directory: {err}"),
            ctx,
        );
    }
    if let Err((code, msg)) = assert_contained_compositions_dir(&real_root, &comp_dir) {
        return comp_error(StatusCode::BAD_REQUEST, code, &msg, ctx);
    }

    let seq = COMP_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = comp_dir.join(format!(".{id}.{}.{seq}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let write_res = options.open(&tmp_path).and_then(|mut f| {
        f.write_all(yaml.as_bytes())?;
        f.sync_all()?;
        Ok(())
    });
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return comp_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            &format!("Failed to write composition file: {err}"),
            ctx,
        );
    }

    match fs::symlink_metadata(&target_path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            let _ = fs::remove_file(&tmp_path);
            return comp_error(
                StatusCode::BAD_REQUEST,
                "symlink_rejected",
                "Target composition path is a symbolic link or non-regular file",
                ctx,
            );
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return comp_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "write_failed",
                &format!("Failed to stat target composition: {err}"),
                ctx,
            );
        }
    }

    if let Err(err) = fs::rename(&tmp_path, &target_path) {
        let _ = fs::remove_file(&tmp_path);
        return comp_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            &format!("Failed to finalize composition file: {err}"),
            ctx,
        );
    }
    drop(comp_guard);

    let new_sha256 = sha256_lower_hex(yaml.as_bytes());
    let rel_path = format!(".agent-flow/compositions/{id}.yaml");
    emit_composition_updated_event(
        ctx,
        &CompositionUpdatedEvent {
            action: "saved",
            project_id: &pid,
            composition_id: id,
            rel_path: &rel_path,
            sha256: Some(&new_sha256),
        },
    )
    .await;
    json_response_opts(
        StatusCode::OK,
        &json!({
            "id": id,
            "selector": rel_path,
            "relPath": rel_path,
            "sha256": new_sha256,
            "check": check,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_delete(
    project_id: &str,
    id: &str,
    query_expected_sha: Option<&str>,
    ctx: &AfHttpContext<'_>,
) -> Response<Full<Bytes>> {
    if is_builtin_id(id) {
        return comp_error(
            StatusCode::FORBIDDEN,
            "builtin_composition_readonly",
            &format!("Built-in composition \"{id}\" is read-only"),
            ctx,
        );
    }
    if !is_valid_composition_slug(id) {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_composition_id",
            &format!("Invalid custom composition ID: {id}"),
            ctx,
        );
    }
    let expected_sha = match parse_delete_expected_sha256(query_expected_sha, ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (pid, real_root) = match resolve_project_root(project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };

    let comp_lock = ctx.composition_lock(&composition_lock_key(&real_root, id));
    let comp_guard = comp_lock.lock().await;

    let comp_dir = match custom_compositions_dir(&real_root) {
        Ok(Some(dir)) => dir,
        Ok(None) => {
            return comp_error(
                StatusCode::NOT_FOUND,
                "composition_not_found",
                &format!("Composition not found: {id}"),
                ctx,
            );
        }
        Err((code, msg)) => return comp_error(StatusCode::BAD_REQUEST, code, &msg, ctx),
    };

    let target_path = comp_dir.join(format!("{id}.yaml"));
    match fs::symlink_metadata(&target_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return comp_error(
                    StatusCode::BAD_REQUEST,
                    "symlink_rejected",
                    "Target composition path is a symbolic link or non-regular file",
                    ctx,
                );
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return comp_error(
                StatusCode::NOT_FOUND,
                "composition_not_found",
                &format!("Composition not found: {id}"),
                ctx,
            );
        }
        Err(err) => {
            return comp_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "delete_failed",
                &format!("Failed to stat composition file: {err}"),
                ctx,
            );
        }
    }
    if let Some(expected) = expected_sha.as_deref() {
        let current_sha256 = match sha256_file_lower_hex(&target_path) {
            Ok(hex) => hex,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return comp_error(
                    StatusCode::NOT_FOUND,
                    "composition_not_found",
                    &format!("Composition not found: {id}"),
                    ctx,
                );
            }
            Err(err) => {
                return comp_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "read_failed",
                    &format!("Failed to read existing composition: {err}"),
                    ctx,
                );
            }
        };
        if let Some(resp) = check_expected_sha256(
            id,
            ExpectedSha256::Match(expected),
            Some(current_sha256.as_str()),
            ctx,
        ) {
            return resp;
        }
    }
    match fs::remove_file(&target_path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return comp_error(
                StatusCode::NOT_FOUND,
                "composition_not_found",
                &format!("Composition not found: {id}"),
                ctx,
            );
        }
        Err(err) => {
            return comp_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "delete_failed",
                &format!("Failed to delete composition file: {err}"),
                ctx,
            );
        }
    }
    drop(comp_guard);

    let rel_path = format!(".agent-flow/compositions/{id}.yaml");
    emit_composition_updated_event(
        ctx,
        &CompositionUpdatedEvent {
            action: "deleted",
            project_id: &pid,
            composition_id: id,
            rel_path: &rel_path,
            sha256: None,
        },
    )
    .await;
    json_response_opts(
        StatusCode::OK,
        &json!({
            "deleted": true,
            "id": id,
            "relPath": rel_path,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

struct CompositionUpdatedEvent<'a> {
    action: &'a str,
    project_id: &'a str,
    composition_id: &'a str,
    rel_path: &'a str,
    sha256: Option<&'a str>,
}

async fn emit_composition_updated_event(
    ctx: &AfHttpContext<'_>,
    event: &CompositionUpdatedEvent<'_>,
) {
    let payload = json!({
        "action": event.action,
        "projectId": event.project_id,
        "compositionId": event.composition_id,
        "relPath": event.rel_path,
        "sha256": event.sha256,
    });
    let _ = run_db(ctx.db, move |db| {
        db.append_event(None, "af.compositions.updated", &payload)
    })
    .await;
}

fn handle_resolve_models(body: &Value, ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let flow_key = body
        .get("flowKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if flow_key.is_empty() {
        return comp_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'flowKey' is required",
            ctx,
        );
    }
    let step_ids: Vec<String> = body
        .get("stepIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let fallback_provider = body.get("fallbackProvider").and_then(Value::as_str);

    let settings = read_settings_json(ctx.data_dir);
    let (default_model, steps) =
        resolve_workflow_models(&settings, flow_key, &step_ids, fallback_provider);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "flowKey": flow_key,
            "default": default_model,
            "steps": steps,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::read_kit_and_active_runs;

    #[test]
    fn unwraps_nested_kit_json_for_custom_workflow_capability() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("af-comp-kit-{nanos}"));
        let data_dir = root.join("data");
        let project_root = root.join("repo");
        let kit_dir = project_root.join(".git/agent-flow/kit");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&kit_dir).expect("kit dir");
        fs::write(
            kit_dir.join("kit.json"),
            json!({
                "kit": {
                    "version": "2.0.0-alpha.2",
                    "capabilities": ["afdesk/1", "afdesk/5"],
                }
            })
            .to_string(),
        )
        .expect("write kit.json");

        let (kit, active_runs) = read_kit_and_active_runs(&data_dir, "proj-1", &project_root);
        assert_eq!(active_runs, 0);
        assert_eq!(kit["version"], "2.0.0-alpha.2");
        assert_eq!(kit["supportsCustomWorkflows"], true);
        assert_eq!(kit["supportsCustomReportWorkflows"], false);
        assert_eq!(kit["capabilities"], json!(["afdesk/1", "afdesk/5"]));

        fs::write(
            kit_dir.join("kit.json"),
            json!({
                "kit": {
                    "version": "2.0.0-alpha.3",
                    "capabilities": ["afdesk/1", "afdesk/5", "afdesk/12"],
                }
            })
            .to_string(),
        )
        .expect("rewrite kit.json");
        let (kit_v12, _) = read_kit_and_active_runs(&data_dir, "proj-1", &project_root);
        assert_eq!(kit_v12["supportsCustomWorkflows"], true);
        assert_eq!(kit_v12["supportsCustomReportWorkflows"], true);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn builtin_report_seeds_are_cloneable_with_doc_gates_clone_yaml() {
        let figure_out = super::BUILTIN_SEEDS
            .iter()
            .find(|seed| seed.id == "figure-out")
            .expect("figure-out seed");
        let figure_out_item = super::build_builtin_item(figure_out, false);
        assert_eq!(figure_out_item["cloneable"], true);
        assert!(figure_out_item.get("cloneYaml").is_none());

        let doc_stage1 = super::BUILTIN_SEEDS
            .iter()
            .find(|seed| seed.id == "doc-stage1")
            .expect("doc-stage1 seed");
        let doc_stage1_item = super::build_builtin_item(doc_stage1, false);
        assert_eq!(doc_stage1_item["cloneable"], true);
        assert!(
            !doc_stage1_item["yaml"]
                .as_str()
                .expect("doc-stage1 yaml")
                .contains("doc_gates")
        );
        assert!(
            doc_stage1_item["cloneYaml"]
                .as_str()
                .expect("doc-stage1 cloneYaml")
                .contains("findings: {kind: findings, phase: verifying, doc_gates: true}")
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_project_af_accepts_contained_kit_symlink_and_rejects_escape() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("af-comp-bin-{nanos}"));
        let repo = root.join("repo");
        let kit_bin = repo.join(".git/agent-flow/kit/bin");
        let af_bin = repo.join(".agent-flow/bin");
        let outside = root.join("outside-af");
        fs::create_dir_all(&kit_bin).expect("kit_bin");
        fs::create_dir_all(&af_bin).expect("af_bin");

        let kit_af = kit_bin.join("af");
        fs::write(&kit_af, "#!/bin/sh\nexit 0\n").expect("write kit af");
        fs::set_permissions(&kit_af, fs::Permissions::from_mode(0o755)).expect("chmod kit af");
        fs::write(&outside, "#!/bin/sh\nexit 0\n").expect("write outside af");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).expect("chmod outside");

        let link_path = af_bin.join("af");
        symlink(&kit_af, &link_path).expect("symlink contained kit af");
        let resolved =
            super::resolve_project_af_executable(&repo).expect("contained symlink resolves");
        assert_eq!(
            resolved,
            fs::canonicalize(&kit_af).expect("canonical kit af")
        );

        fs::remove_file(&link_path).expect("remove first symlink");
        symlink(&outside, &link_path).expect("symlink outside af");
        assert!(super::resolve_project_af_executable(&repo).is_none());

        let _ = fs::remove_dir_all(&root);
    }
}
