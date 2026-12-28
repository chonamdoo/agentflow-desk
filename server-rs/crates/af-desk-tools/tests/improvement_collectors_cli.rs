use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use af_desk_tools::improvement_collectors::additional_signals::{
    SIGNAL_BACKLOG, SIGNAL_COST, SIGNAL_PERFORMANCE, SIGNAL_RECURRENCE, SIGNAL_UNUSED_CODE,
};
use af_desk_tools::improvement_collectors::coding_signals::{
    SIGNAL_ARCHITECTURE_BOUNDARIES, SIGNAL_BUILD_TEST_REGRESSIONS, SIGNAL_DEAD_OR_UNWIRED_SURFACES,
    SIGNAL_RUN_OUTCOMES, SIGNAL_TEST_HYGIENE,
};
use af_desk_tools::improvement_collectors::report_builder::{
    EMPTY_CANDIDATES_SUMMARY_KO, GENERAL_SKIPPED_CODING_NOTICE_KO, MAX_CANDIDATES,
    render_offline_html,
};
use af_desk_tools::improvement_collectors::scope_guard::{ByteBudget, LinkCheck, ScopeGuard};
use af_desk_tools::improvement_collectors::universal_signals::{
    SIGNAL_BROKEN_INTERNAL_LINKS, SIGNAL_MISSING_NEXT_ACTIONS, SIGNAL_STALE_OR_CONFLICTING_DOCS,
    SIGNAL_WORKFLOW_FRICTION,
};
use af_desk_tools::improvement_collectors::{
    BacklogItemRecord, CandidateScope, CollectorLimits, EffortLevel, EvidenceKind, EvidenceRef,
    EvidenceStrength, HistorySessionRecord, ImpactLevel, ImprovementCollectorInput,
    ImprovementCollectorReport, ImprovementScope, RawCandidate, RunOutcomeEntry, SignalStatus,
    UsageEntryRecord, collect_improvement_signals,
};
use af_protocol::{
    CiSample, ComputeSample, HistorySource, IMPROVEMENT_INPUT_SCHEMA, ImprovementInput,
    ImprovementSample, Span, TestsSample, ToolsSample,
};
use tempfile::TempDir;

const AS_OF_MS: i64 = 1_798_416_000_000;
const DAY_MS: i64 = 86_400_000;

fn write_file(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(path, content).expect("write fixture file");
}

fn base_input(root: &Path, scope: ImprovementScope) -> ImprovementCollectorInput {
    ImprovementCollectorInput {
        project_name: "demo-project".to_string(),
        project_root: root.to_path_buf(),
        improvement_scope: scope,
        code_scope_globs: Vec::new(),
        as_of_ms: AS_OF_MS,
        limits: CollectorLimits::default(),
        history_sessions: Vec::new(),
        run_outcomes: Vec::new(),
        board_json: None,
        run_summaries_json: BTreeMap::new(),
        run_events_jsonl: BTreeMap::new(),
        run_costs_json: BTreeMap::new(),
        improvement_input: None,
        usage_entries: Vec::new(),
        usage_csv: None,
        backlog_items: Vec::new(),
        extra_candidates: Vec::new(),
    }
}

fn make_oversized_rust(lines: usize) -> String {
    let mut out = String::new();
    for i in 0..lines {
        out.push_str(&format!("pub fn f_{i}() -> usize {{ {i} }}\n"));
    }
    out
}

fn make_candidate(
    id: &str,
    scope: CandidateScope,
    impact: ImpactLevel,
    recurrence_count: usize,
    evidence_strength: EvidenceStrength,
    evidence: Vec<EvidenceRef>,
) -> RawCandidate {
    RawCandidate {
        id: id.to_string(),
        signal_key: if scope == CandidateScope::General {
            SIGNAL_WORKFLOW_FRICTION.to_string()
        } else {
            SIGNAL_RUN_OUTCOMES.to_string()
        },
        scope,
        title: format!("후보 {id}"),
        action_kind: if scope == CandidateScope::General {
            "문서 수정 초안".to_string()
        } else {
            "delegate-af".to_string()
        },
        impact,
        recurrence_count,
        evidence_strength,
        effort: EffortLevel::Low,
        evidence,
        summary: format!("요약 {id}"),
        verification: "검증 기준".to_string(),
        rollback: "되돌리기 기준".to_string(),
        refutation_note: "반증 확인 통과".to_string(),
    }
}

#[test]
fn general_project_with_git_emits_zero_coding_signals_and_jargon() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), ".git/HEAD", "ref: refs/heads/main\n");
    write_file(
        dir.path(),
        ".git/config",
        "[core]\nrepositoryformatversion = 0\n",
    );
    write_file(dir.path(), "src/big.rs", &make_oversized_rust(1050));
    write_file(dir.path(), "src/stale.bak", "old backup");
    write_file(
        dir.path(),
        "notes/plan_a.md",
        "# 출시 일정\n최종 수정: 2026-10-01\n- [ ] 보도자료 초안 정리\n참고: [없는문서](missing.md)\n",
    );
    write_file(
        dir.path(),
        "notes/plan_b.md",
        "# 출시 일정\n최종 수정: 2026-11-15\n",
    );

    let mut input = base_input(dir.path(), ImprovementScope::General);
    input.history_sessions = vec![
        HistorySessionRecord {
            session_id: "sess-1".to_string(),
            status: "failed".to_string(),
            retry_count: 2,
            unresolved_questions: 1,
            issue_key: Some("일정_불일치".to_string()),
            duration_ms: Some(15_000),
        },
        HistorySessionRecord {
            session_id: "sess-2".to_string(),
            status: "failed".to_string(),
            retry_count: 2,
            unresolved_questions: 0,
            issue_key: Some("일정_불일치".to_string()),
            duration_ms: Some(12_000),
        },
    ];
    input.run_outcomes = vec![
        RunOutcomeEntry {
            run_id: "run-code-1".to_string(),
            category: "ci".to_string(),
            status: "failed".to_string(),
            error_signature: Some("cargo_build_failed".to_string()),
            retries: 3,
        },
        RunOutcomeEntry {
            run_id: "run-code-2".to_string(),
            category: "ci".to_string(),
            status: "failed".to_string(),
            error_signature: Some("cargo_build_failed".to_string()),
            retries: 3,
        },
    ];
    input.backlog_items = vec![BacklogItemRecord {
        id: "code-item-1".to_string(),
        title: "refactor crate".to_string(),
        status: "open".to_string(),
        scope: CandidateScope::Coding,
        owner: None,
        next_action: None,
        created_at_ms: Some(AS_OF_MS - 30 * DAY_MS),
        last_activity_ms: None,
    }];
    input.extra_candidates = vec![make_candidate(
        "injected-coding",
        CandidateScope::Coding,
        ImpactLevel::High,
        99,
        EvidenceStrength::Strong,
        vec![EvidenceRef {
            kind: EvidenceKind::FileLine,
            reference: "src/big.rs:1".to_string(),
            detail: None,
        }],
    )];

    let report = collect_improvement_signals(&input).expect("general report");
    let signal_keys: BTreeSet<&str> = report.signals.iter().map(|s| s.key.as_str()).collect();
    for forbidden in [
        SIGNAL_RUN_OUTCOMES,
        SIGNAL_ARCHITECTURE_BOUNDARIES,
        SIGNAL_TEST_HYGIENE,
        SIGNAL_BUILD_TEST_REGRESSIONS,
        SIGNAL_DEAD_OR_UNWIRED_SURFACES,
        SIGNAL_UNUSED_CODE,
    ] {
        assert!(
            !signal_keys.contains(forbidden),
            "unexpected coding signal {forbidden}"
        );
    }
    assert!(signal_keys.contains(SIGNAL_STALE_OR_CONFLICTING_DOCS));
    assert!(signal_keys.contains(SIGNAL_BROKEN_INTERNAL_LINKS));
    assert!(signal_keys.contains(SIGNAL_WORKFLOW_FRICTION));
    assert!(signal_keys.contains(SIGNAL_MISSING_NEXT_ACTIONS));
    assert!(signal_keys.contains(SIGNAL_PERFORMANCE));
    assert!(signal_keys.contains(SIGNAL_RECURRENCE));
    assert!(signal_keys.contains(SIGNAL_COST));
    assert!(signal_keys.contains(SIGNAL_BACKLOG));

    assert_eq!(
        report.skipped_notice.as_deref(),
        Some(GENERAL_SKIPPED_CODING_NOTICE_KO)
    );
    assert!(report.candidates.len() <= MAX_CANDIDATES);
    assert!(!report.candidates.is_empty());
    for candidate in &report.candidates {
        assert_eq!(candidate.scope, CandidateScope::General);
        for ev in &candidate.evidence {
            assert!(!ev.reference.contains("src/"));
            assert!(!ev.reference.contains(".git"));
            assert!(!ev.reference.contains("run-code-"));
        }
    }
    assert!(
        report
            .dropped_candidates
            .iter()
            .any(|d| d.reason_code == "general_project")
    );
    let json_text = serde_json::to_string(&report).expect("serialize general report");
    assert!(!json_text.contains("injected-coding"));
    for forbidden_general in [
        "코드 점검",
        "코드 블록",
        "turns=",
        "p90=",
        "drops=",
        "unused_code",
        "run_outcomes",
    ] {
        assert!(
            !json_text.contains(forbidden_general),
            "found forbidden wording {forbidden_general} in general JSON"
        );
    }

    let lower_md = report.markdown_summary.to_ascii_lowercase();
    for jargon in [
        "delegate-af",
        "improvement_scope",
        "improvementscope",
        "codescopeglobs",
        "verifiedscope",
        "unverifiedscope",
        "cargo",
        "git log",
        "unused_code",
        "run_outcomes",
        "theo #",
    ] {
        assert!(
            !lower_md.contains(jargon),
            "found coding jargon {jargon} in general summary"
        );
    }
}

#[test]
fn mixed_project_enforces_code_scope_globs_and_keeps_outside_docs() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/big.rs", &make_oversized_rust(1020));
    write_file(dir.path(), "src/old.bak", "legacy artifact");
    write_file(
        dir.path(),
        "src/slow.rs",
        "pub async fn load() {\n    let _ = std::fs::read_to_string(\"a\");\n}\n",
    );
    write_file(dir.path(), "src/unused_helper.rs", "fn orphan_fn() {}\n");
    write_file(
        dir.path(),
        "src/in_scope_doc.md",
        "# 코드 내부 메모\n최종 수정: 2020-01-01\n",
    );
    write_file(
        dir.path(),
        "outside/huge_ignored.rs",
        &make_oversized_rust(1200),
    );
    write_file(dir.path(), "outside/ignored.bak", "should not be scanned");
    write_file(
        dir.path(),
        "docs/spec_a.md",
        "# 기획 초안\n최종 수정: 2026-08-01\n- [ ] 검토 요청\n연결: [없음](nope.md)\n",
    );
    write_file(
        dir.path(),
        "docs/spec_b.md",
        "# 기획 초안\n최종 수정: 2026-11-20\n",
    );

    let mut input = base_input(dir.path(), ImprovementScope::Mixed);
    input.code_scope_globs = vec!["src/**".to_string()];
    input.extra_candidates = vec![make_candidate(
        "outside-coding-candidate",
        CandidateScope::Coding,
        ImpactLevel::High,
        50,
        EvidenceStrength::Strong,
        vec![EvidenceRef {
            kind: EvidenceKind::FileLine,
            reference: "outside/huge_ignored.rs:1".to_string(),
            detail: None,
        }],
    )];

    let report = collect_improvement_signals(&input).expect("mixed report");
    assert_eq!(report.improvement_scope, ImprovementScope::Mixed);
    assert_eq!(report.code_scope_globs, vec!["src/**".to_string()]);
    assert!(report.candidates.len() <= MAX_CANDIDATES);

    for candidate in &report.candidates {
        match candidate.scope {
            CandidateScope::Coding => {
                for ev in &candidate.evidence {
                    if ev.kind == EvidenceKind::FileLine {
                        assert!(
                            ev.reference.starts_with("src/"),
                            "coding evidence escaped codeScopeGlobs: {}",
                            ev.reference
                        );
                    }
                    assert!(!ev.reference.contains("outside/"));
                }
            }
            CandidateScope::General => {
                for ev in &candidate.evidence {
                    if ev.kind == EvidenceKind::DocLine {
                        assert!(
                            ev.reference.starts_with("docs/"),
                            "general doc evidence overlapped codeScopeGlobs: {}",
                            ev.reference
                        );
                    }
                }
            }
        }
    }

    assert!(
        report
            .dropped_candidates
            .iter()
            .any(|d| d.id == "outside-coding-candidate" && d.reason_code == "outside_code_scope")
    );
    assert!(
        report
            .signals
            .iter()
            .any(|s| s.key == SIGNAL_ARCHITECTURE_BOUNDARIES && s.finding_count >= 1)
    );
    assert!(
        report
            .signals
            .iter()
            .any(|s| s.key == SIGNAL_BROKEN_INTERNAL_LINKS && s.finding_count == 1)
    );
    assert!(
        report
            .signals
            .iter()
            .any(|s| s.key == SIGNAL_STALE_OR_CONFLICTING_DOCS && s.finding_count >= 1)
    );
}

#[test]
fn mixed_and_general_reject_invalid_globs_and_skip_symlinks() {
    let dir = TempDir::new().expect("temp dir");
    let external = TempDir::new().expect("external dir");
    write_file(
        external.path(),
        "secret.md",
        "# 비밀\n최종 수정: 2020-01-01\n",
    );
    write_file(
        dir.path(),
        "docs/ok.md",
        "# 정상 문서\n최종 수정: 2026-12-20\n",
    );

    let mut missing_mixed = base_input(dir.path(), ImprovementScope::Mixed);
    assert!(collect_improvement_signals(&missing_mixed).is_err());

    missing_mixed.code_scope_globs = vec!["../escape/**".to_string()];
    assert!(collect_improvement_signals(&missing_mixed).is_err());

    missing_mixed.code_scope_globs = vec!["/abs/path/**".to_string()];
    assert!(collect_improvement_signals(&missing_mixed).is_err());

    let mut general_with_glob = base_input(dir.path(), ImprovementScope::General);
    general_with_glob.code_scope_globs = vec!["src/**".to_string()];
    assert!(collect_improvement_signals(&general_with_glob).is_err());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            external.path().join("secret.md"),
            dir.path().join("docs/link.md"),
        )
        .expect("create symlink");
        let input = base_input(dir.path(), ImprovementScope::General);
        let report = collect_improvement_signals(&input).expect("symlink skipped");
        assert!(report.candidates.is_empty());
        assert!(
            report
                .scope_boundary
                .unverified_scope
                .iter()
                .any(|s| s.contains("연결 링크"))
        );
    }
}

#[test]
fn coding_project_collects_all_14_signals_with_real_evidence() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/guide.md",
        "# 안내\n최종 수정: 2026-12-20\n- [ ] 정리\n[깨짐](missing.md)\n",
    );
    write_file(dir.path(), "src/lib.rs", "pub mod active;\n");
    write_file(
        dir.path(),
        "src/active.rs",
        "pub async fn fetch_all() {\n    let _ = std::fs::read_to_string(\"x\");\n    for _i in 0..3 {\n        let _ = reqwest::get(\"http://127.0.0.1\");\n    }\n}\nfn unused_private_helper() {}\n",
    );
    write_file(dir.path(), "src/orphan_module.rs", "pub fn alone() {}\n");
    write_file(dir.path(), "src/monolith.rs", &make_oversized_rust(1005));
    write_file(dir.path(), "src/old.tmp", "temp");
    write_file(
        dir.path(),
        "tests/sample_test.rs",
        "#[test]\nfn trivial() {\n    assert!(true);\n}\n",
    );

    let board = r#"{"schema":"af-board/1","projects":[{"id":"p1","board":{"runs":[{"run":"r1","desired":"done","intent_pending":false,"card_state":"done"},{"run":"r2","desired":"aborted","intent_pending":false,"card_state":"aborted"}],"prs":[{"run":"r1","merged":true}],"requests":[]}}]}"#;
    let events_r1 = "{\"schema\":\"af-events/1\",\"name\":\"run.done\",\"attributes\":{\"agent_flow.seq\":1,\"agent_flow.run_id\":\"r1\"}}\n";
    let events_r2 = "{\"schema\":\"af-events/1\",\"name\":\"run.aborted\",\"attributes\":{\"agent_flow.seq\":1,\"agent_flow.run_id\":\"r2\"}}\n";
    let usage_csv = "ts,sessionId,turnId,projectId,provider,model,role,inputTokens,outputTokens,cacheReadTokens,cacheWriteTokens,reasoningTokens,reportedCostUsd,costUsd,costSource,source,threadId,turnKind,apiRequestCount,lastContextTokens,cacheWrite5mTokens,cacheWrite1hTokens,idleGapMs,prefixSha256,peakContextTokens,startedAt\n1,s1,t1,p1,prov,m1,assistant,120000,1000,0,0,0,1.2,1.2,reported,api,th-1,normal,1,120000,0,0,1000,aaa,120000,1\n";

    let improvement_input = ImprovementInput {
        schema: IMPROVEMENT_INPUT_SCHEMA.to_string(),
        project_id: "p1".to_string(),
        commit: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()),
        as_of_ms: AS_OF_MS,
        environment: "test".to_string(),
        input_digest: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
            .to_string(),
        checks: vec![
            "history".to_string(),
            "compute".to_string(),
            "tools".to_string(),
            "tests".to_string(),
            "ci".to_string(),
        ],
        sources: vec![HistorySource {
            device_id: "dev-1".to_string(),
            source_id: "src-1".to_string(),
            installed: Some(true),
            retention_from_ms: Some(AS_OF_MS - 30 * DAY_MS),
            last_sync_ms: Some(AS_OF_MS),
            covered: vec![Span {
                from_ms: AS_OF_MS - 30 * DAY_MS,
                until_ms: AS_OF_MS,
            }],
            cursor: None,
        }],
        samples: vec![
            ImprovementSample::Compute(ComputeSample {
                id: "c1".to_string(),
                at_ms: AS_OF_MS - 1000,
                target: "host".to_string(),
                evidence_ref: "ref-c1".to_string(),
                device_id: "dev-1".to_string(),
                cpu_busy_ratio: Some(0.92),
                memory_used_bytes: Some(80),
                memory_total_bytes: Some(100),
                waiting_tasks_count: 2,
            }),
            ImprovementSample::Tools(ToolsSample {
                id: "tl1".to_string(),
                at_ms: AS_OF_MS - 1000,
                target: "search".to_string(),
                evidence_ref: "ref-tl1".to_string(),
                turn_id: "turn-1".to_string(),
                call_id: "call-1".to_string(),
                tool: "search".to_string(),
                duration_ms: Some(1200),
                retry_of: None,
            }),
            ImprovementSample::Tests(TestsSample {
                id: "ts1".to_string(),
                at_ms: AS_OF_MS - 2000,
                target: "suite".to_string(),
                evidence_ref: "ref-ts1".to_string(),
                run_id: "test-run-1".to_string(),
                seconds: 42.0,
                passed: 10,
                failed: 2,
                ignored: 0,
                exit_code: 1,
            }),
            ImprovementSample::Tests(TestsSample {
                id: "ts2".to_string(),
                at_ms: AS_OF_MS - 1000,
                target: "suite".to_string(),
                evidence_ref: "ref-ts2".to_string(),
                run_id: "test-run-2".to_string(),
                seconds: 38.0,
                passed: 10,
                failed: 1,
                ignored: 0,
                exit_code: 1,
            }),
            ImprovementSample::Ci(CiSample {
                id: "ci1".to_string(),
                at_ms: AS_OF_MS - 1000,
                target: "ci".to_string(),
                evidence_ref: "ref-ci1".to_string(),
                run_id: "ci-run-1".to_string(),
                job_id: "check".to_string(),
                needs: Vec::new(),
                duration_ms: 5000,
                success: false,
            }),
        ],
    };

    let mut input = base_input(dir.path(), ImprovementScope::Coding);
    input.board_json = Some(board.to_string());
    input
        .run_events_jsonl
        .insert("p1/r1".to_string(), vec![events_r1.to_string()]);
    input
        .run_events_jsonl
        .insert("p1/r2".to_string(), vec![events_r2.to_string()]);
    input.usage_csv = Some(usage_csv.to_string());
    input.improvement_input = Some(improvement_input);
    input.usage_entries = vec![UsageEntryRecord {
        run_id: "u1".to_string(),
        input_tokens: 150_000,
        output_tokens: 5_000,
        retries: 3,
        cost_usd: Some(2.5),
    }];
    input.run_outcomes = vec![
        RunOutcomeEntry {
            run_id: "run-a".to_string(),
            category: "test".to_string(),
            status: "failed".to_string(),
            error_signature: Some("timeout_db_lock".to_string()),
            retries: 2,
        },
        RunOutcomeEntry {
            run_id: "run-a".to_string(),
            category: "test".to_string(),
            status: "failed".to_string(),
            error_signature: Some("timeout_db_lock".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "run-b".to_string(),
            category: "test".to_string(),
            status: "failed".to_string(),
            error_signature: Some("timeout_db_lock".to_string()),
            retries: 2,
        },
    ];
    input.history_sessions = vec![
        HistorySessionRecord {
            session_id: "h1".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 1,
            issue_key: Some("question_loop".to_string()),
            duration_ms: Some(1500),
        },
        HistorySessionRecord {
            session_id: "h2".to_string(),
            status: "stalled".to_string(),
            retry_count: 2,
            unresolved_questions: 1,
            issue_key: Some("question_loop".to_string()),
            duration_ms: Some(2500),
        },
    ];
    input.backlog_items = vec![
        BacklogItemRecord {
            id: "b1".to_string(),
            title: "stale task".to_string(),
            status: "open".to_string(),
            scope: CandidateScope::Coding,
            owner: None,
            next_action: None,
            created_at_ms: Some(AS_OF_MS - 30 * DAY_MS),
            last_activity_ms: Some(AS_OF_MS - 20 * DAY_MS),
        },
        BacklogItemRecord {
            id: "b2".to_string(),
            title: "stale task".to_string(),
            status: "open".to_string(),
            scope: CandidateScope::Coding,
            owner: None,
            next_action: None,
            created_at_ms: Some(AS_OF_MS - 25 * DAY_MS),
            last_activity_ms: Some(AS_OF_MS - 15 * DAY_MS),
        },
    ];

    let report = collect_improvement_signals(&input).expect("coding report");
    assert_eq!(report.signals.len(), 14);
    let keys: BTreeSet<&str> = report.signals.iter().map(|s| s.key.as_str()).collect();
    for expected in [
        SIGNAL_STALE_OR_CONFLICTING_DOCS,
        SIGNAL_BROKEN_INTERNAL_LINKS,
        SIGNAL_WORKFLOW_FRICTION,
        SIGNAL_MISSING_NEXT_ACTIONS,
        SIGNAL_RUN_OUTCOMES,
        SIGNAL_ARCHITECTURE_BOUNDARIES,
        SIGNAL_TEST_HYGIENE,
        SIGNAL_BUILD_TEST_REGRESSIONS,
        SIGNAL_DEAD_OR_UNWIRED_SURFACES,
        SIGNAL_PERFORMANCE,
        SIGNAL_RECURRENCE,
        SIGNAL_UNUSED_CODE,
        SIGNAL_COST,
        SIGNAL_BACKLOG,
    ] {
        assert!(keys.contains(expected), "missing signal {expected}");
    }
    let recurrence = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_RECURRENCE)
        .expect("recurrence signal");
    assert_eq!(
        recurrence.metrics.get("maxDistinctRunCount").copied(),
        Some(2.0)
    );
    let arch = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_ARCHITECTURE_BOUNDARIES)
        .expect("arch signal");
    assert_eq!(arch.metrics.get("oversizedFileCount").copied(), Some(1.0));
    let unused = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_UNUSED_CODE)
        .expect("unused signal");
    assert_eq!(unused.metrics.get("staleArtifactCount").copied(), Some(1.0));
    assert_eq!(report.candidates.len(), MAX_CANDIDATES);
    assert!(report.requires_owner_selection);
    for cand in &report.candidates {
        assert!(!cand.evidence.is_empty());
    }
}

#[test]
fn report_builder_caps_at_three_ranks_deterministically_and_drops_unverified() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "docs/ok.md", "# 정상\n최종 수정: 2026-12-20\n");

    let mut input = base_input(dir.path(), ImprovementScope::Coding);
    input.run_outcomes = ["r1", "r2", "r3", "r4", "r5"]
        .into_iter()
        .map(|id| RunOutcomeEntry {
            run_id: id.to_string(),
            category: "run".to_string(),
            status: "ok".to_string(),
            error_signature: None,
            retries: 0,
        })
        .collect();
    input.extra_candidates = vec![
        make_candidate(
            "no-evidence",
            CandidateScope::Coding,
            ImpactLevel::High,
            99,
            EvidenceStrength::Strong,
            vec![],
        ),
        make_candidate(
            "bad-line-zero",
            CandidateScope::Coding,
            ImpactLevel::High,
            99,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/a.rs:0".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "empty-run-id",
            CandidateScope::Coding,
            ImpactLevel::High,
            99,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "   ".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "cand-z",
            CandidateScope::Coding,
            ImpactLevel::High,
            3,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "r1".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "cand-a",
            CandidateScope::Coding,
            ImpactLevel::High,
            3,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "r2".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "cand-top",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::WorthExploring,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "r3".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "cand-low",
            CandidateScope::Coding,
            ImpactLevel::Medium,
            10,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "r4".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "cand-weak",
            CandidateScope::Coding,
            ImpactLevel::High,
            3,
            EvidenceStrength::Speculative,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "r5".to_string(),
                detail: None,
            }],
        ),
    ];

    let report = collect_improvement_signals(&input).expect("report");
    let ids: Vec<&str> = report.candidates.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["cand-top", "cand-a", "cand-z"]);
    assert_eq!(report.candidates[0].rank, 1);
    assert_eq!(report.candidates[1].rank, 2);
    assert_eq!(report.candidates[2].rank, 3);

    let dropped_map: BTreeMap<&str, &str> = report
        .dropped_candidates
        .iter()
        .map(|d| (d.id.as_str(), d.reason_code.as_str()))
        .collect();
    assert_eq!(dropped_map.get("no-evidence"), Some(&"missing_evidence"));
    assert_eq!(dropped_map.get("bad-line-zero"), Some(&"missing_evidence"));
    assert_eq!(dropped_map.get("empty-run-id"), Some(&"missing_evidence"));
    assert_eq!(dropped_map.get("cand-weak"), Some(&"capped_max_3"));
    assert_eq!(dropped_map.get("cand-low"), Some(&"capped_max_3"));
}

#[test]
fn zero_candidates_returns_calm_summary_and_no_selection_required() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/clean.md",
        "# 기록\n최종 수정: 2026-12-20\n모두 정리됨.\n",
    );

    let input = base_input(dir.path(), ImprovementScope::General);
    let report = collect_improvement_signals(&input).expect("clean general report");
    assert!(report.candidates.is_empty());
    assert!(!report.requires_owner_selection);
    assert_eq!(report.summary_ko, EMPTY_CANDIDATES_SUMMARY_KO);
    assert!(
        report
            .markdown_summary
            .contains(EMPTY_CANDIDATES_SUMMARY_KO)
    );
    assert!(!report.markdown_summary.contains("다음 행동 (1건 선택)"));
    assert!(!report.markdown_summary.contains("승인"));
}

#[test]
fn backlog_excludes_recently_active_items() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/clean.md",
        "# 기록\n최종 수정: 2026-12-20\n",
    );

    let mut input = base_input(dir.path(), ImprovementScope::General);
    input.backlog_items = vec![
        BacklogItemRecord {
            id: "active-1".to_string(),
            title: "same title".to_string(),
            status: "open".to_string(),
            scope: CandidateScope::General,
            owner: Some("alice".to_string()),
            next_action: Some("다음 주 확인".to_string()),
            created_at_ms: Some(AS_OF_MS - 40 * DAY_MS),
            last_activity_ms: Some(AS_OF_MS - 2 * DAY_MS),
        },
        BacklogItemRecord {
            id: "active-2".to_string(),
            title: "same title".to_string(),
            status: "open".to_string(),
            scope: CandidateScope::General,
            owner: Some("bob".to_string()),
            next_action: Some("다음 주 확인".to_string()),
            created_at_ms: Some(AS_OF_MS - 35 * DAY_MS),
            last_activity_ms: Some(AS_OF_MS - DAY_MS),
        },
    ];
    let report = collect_improvement_signals(&input).expect("backlog report");
    let backlog = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_BACKLOG)
        .expect("backlog signal");
    assert_eq!(
        backlog.metrics.get("recentActiveExcluded").copied(),
        Some(2.0)
    );
    assert_eq!(backlog.metrics.get("staleCount").copied(), Some(0.0));
    assert_eq!(backlog.metrics.get("duplicateCount").copied(), Some(0.0));
    assert!(report.candidates.is_empty());
}

#[test]
fn cli_subcommand_json_markdown_and_csp_safe_html() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/note.md",
        "# 회의록\n최종 수정: 2026-12-20\n[깨진링크](gone.md)\n",
    );
    let input = base_input(dir.path(), ImprovementScope::General);
    let input_path = dir.path().join("input.json");
    fs::write(
        &input_path,
        serde_json::to_string(&input).expect("serialize input"),
    )
    .expect("write input json");

    let bin = env!("CARGO_BIN_EXE_af-desk-tools");
    let json_out = Command::new(bin)
        .args([
            "collect-improvement-signals",
            "--input",
            input_path.to_str().expect("utf8 path"),
            "--format",
            "json",
        ])
        .output()
        .expect("run json cli");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: ImprovementCollectorReport =
        serde_json::from_slice(&json_out.stdout).expect("parse report json");
    assert_eq!(parsed.improvement_scope, ImprovementScope::General);
    assert_eq!(parsed.candidates.len(), 1);

    let md_out = Command::new(bin)
        .args([
            "collect-improvement-signals",
            "--input",
            input_path.to_str().expect("utf8 path"),
            "--format",
            "markdown",
        ])
        .output()
        .expect("run markdown cli");
    assert_eq!(md_out.status.code(), Some(0));
    let md_text = String::from_utf8(md_out.stdout).expect("utf8 md");
    assert!(md_text.contains("프로젝트 점검 요약"));

    let html_out = Command::new(bin)
        .args([
            "collect-improvement-signals",
            "--input",
            input_path.to_str().expect("utf8 path"),
            "--format",
            "html",
        ])
        .output()
        .expect("run html cli");
    assert_eq!(html_out.status.code(), Some(0));
    let html_text = String::from_utf8(html_out.stdout).expect("utf8 html");
    assert!(!html_text.contains("<script"));
    assert!(!html_text.contains("http://"));
    assert!(!html_text.contains("https://"));
    assert!(html_text.contains("프로젝트 점검 리포트"));
}

#[test]
fn scope_guard_blocks_intermediate_git_symlink_and_unix_backslash_paths() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), ".git/config", "[core]\n");
    write_file(dir.path(), "docs/guide.md", "# 안내\n");
    write_file(dir.path(), "src/real.rs", "pub fn ok() {}\n");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join(".git"), dir.path().join("alias"))
            .expect("create root symlink to .git");
        std::os::unix::fs::symlink(dir.path().join(".git"), dir.path().join("docs/sub"))
            .expect("create docs symlink to .git");

        for scope in [
            ImprovementScope::General,
            ImprovementScope::Mixed,
            ImprovementScope::Coding,
        ] {
            let globs = if scope == ImprovementScope::Mixed {
                vec!["src/**".to_string()]
            } else {
                Vec::new()
            };
            let guard = ScopeGuard::new(scope, dir.path(), &globs, CollectorLimits::default())
                .expect("guard");
            assert!(
                guard
                    .resolve_existing_file_safe(&dir.path().join("alias/config"))
                    .is_none()
            );
            assert!(
                guard
                    .resolve_existing_file_safe(&dir.path().join("docs/sub/config"))
                    .is_none()
            );
            assert!(
                guard
                    .resolve_existing_file_safe(Path::new("alias/config"))
                    .is_none()
            );
            assert_eq!(
                guard.resolve_doc_link_target("docs/guide.md", "sub/config"),
                LinkCheck::EscapesRoot
            );
            assert_eq!(
                guard.resolve_doc_link_target("docs/guide.md", "../.git/config"),
                LinkCheck::EscapesRoot
            );
        }
    }

    let mixed_guard = ScopeGuard::new(
        ImprovementScope::Mixed,
        dir.path(),
        &["src/**".to_string()],
        CollectorLimits::default(),
    )
    .expect("mixed guard");
    assert!(!mixed_guard.matches_code_scope("src\\outside.rs"));
    assert!(!mixed_guard.allows_code_file("src\\outside.rs"));
    assert!(!mixed_guard.matches_code_scope(" src/real.rs"));
    assert!(mixed_guard.matches_code_scope("src/real.rs"));
    let expected_real = dir
        .path()
        .join("src/real.rs")
        .canonicalize()
        .expect("canon");
    assert_eq!(
        mixed_guard.resolve_existing_file_safe(Path::new("src/real.rs")),
        Some(expected_real.clone())
    );
    assert_eq!(
        mixed_guard.resolve_existing_file_safe(&expected_real),
        Some(expected_real)
    );
    assert_eq!(
        mixed_guard.resolve_doc_link_target("docs/guide.md", "../src/real.rs"),
        LinkCheck::Valid
    );
}

#[test]
fn extra_candidates_reject_spoofed_scope_missing_lines_and_bogus_commands() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/ok.rs", "pub fn a() {}\npub fn b() {}\n");
    write_file(
        dir.path(),
        "docs/note.md",
        "# 안내\n최종 수정: 2026-12-20\n",
    );

    let mut general = base_input(dir.path(), ImprovementScope::General);
    let mut spoofed = make_candidate(
        "spoofed-unused-code",
        CandidateScope::General,
        ImpactLevel::High,
        10,
        EvidenceStrength::Strong,
        vec![EvidenceRef {
            kind: EvidenceKind::DocLine,
            reference: "docs/note.md:1".to_string(),
            detail: None,
        }],
    );
    spoofed.signal_key = SIGNAL_UNUSED_CODE.to_string();
    let mut file_line_general = make_candidate(
        "file-line-on-general",
        CandidateScope::General,
        ImpactLevel::High,
        10,
        EvidenceStrength::Strong,
        vec![EvidenceRef {
            kind: EvidenceKind::FileLine,
            reference: "src/ok.rs:1".to_string(),
            detail: None,
        }],
    );
    file_line_general.signal_key = SIGNAL_WORKFLOW_FRICTION.to_string();
    general.extra_candidates = vec![spoofed, file_line_general];

    let general_report = collect_improvement_signals(&general).expect("general report");
    assert!(general_report.candidates.is_empty());
    let general_json = serde_json::to_string(&general_report).expect("json");
    assert!(!general_json.contains("spoofed-unused-code"));
    assert!(!general_json.contains("file-line-on-general"));
    assert!(!general_json.contains("unused_code"));

    let mut coding = base_input(dir.path(), ImprovementScope::Coding);
    coding.code_scope_globs = vec!["src/**".to_string()];
    coding.extra_candidates = vec![
        make_candidate(
            "missing-file-line",
            CandidateScope::Coding,
            ImpactLevel::High,
            10,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/missing.rs:999999".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "out-of-range-line",
            CandidateScope::Coding,
            ImpactLevel::High,
            10,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/ok.rs:999999".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "bogus-command",
            CandidateScope::Coding,
            ImpactLevel::High,
            10,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::Command,
                reference: "cargo clippy --fake".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "doc-line-on-coding",
            CandidateScope::Coding,
            ImpactLevel::High,
            10,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::DocLine,
                reference: "docs/note.md:1".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "backslash-on-coding",
            CandidateScope::Coding,
            ImpactLevel::High,
            10,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src\\outside.rs:1".to_string(),
                detail: None,
            }],
        ),
    ];

    let coding_report = collect_improvement_signals(&coding).expect("coding report");
    assert!(coding_report.candidates.is_empty());
    let dropped: BTreeMap<&str, &str> = coding_report
        .dropped_candidates
        .iter()
        .map(|d| (d.id.as_str(), d.reason_code.as_str()))
        .collect();
    assert_eq!(
        dropped.get("missing-file-line"),
        Some(&"unverified_evidence")
    );
    assert_eq!(
        dropped.get("out-of-range-line"),
        Some(&"unverified_evidence")
    );
    assert_eq!(dropped.get("bogus-command"), Some(&"unverified_evidence"));
    assert_eq!(
        dropped.get("doc-line-on-coding"),
        Some(&"outside_code_scope")
    );
    assert_eq!(
        dropped.get("backslash-on-coding"),
        Some(&"missing_evidence")
    );
}

#[test]
fn mixed_skips_unbound_run_history_coding_signals() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/guide.md",
        "# 안내\n최종 수정: 2026-12-20\n",
    );

    let mut input = base_input(dir.path(), ImprovementScope::Mixed);
    input.code_scope_globs = vec!["src/**".to_string()];
    input.run_outcomes = vec![
        RunOutcomeEntry {
            run_id: "unbound-1".to_string(),
            category: "ci".to_string(),
            status: "failed".to_string(),
            error_signature: Some("build_failed".to_string()),
            retries: 2,
        },
        RunOutcomeEntry {
            run_id: "unbound-2".to_string(),
            category: "ci".to_string(),
            status: "failed".to_string(),
            error_signature: Some("build_failed".to_string()),
            retries: 2,
        },
    ];
    input.board_json = Some(
        r#"{"schema":"af-board/1","projects":[{"id":"p1","board":{"runs":[{"run":"r1","desired":"aborted","intent_pending":false,"card_state":"aborted"}],"prs":[],"requests":[]}}]}"#.to_string(),
    );

    let report = collect_improvement_signals(&input).expect("mixed unbound report");
    assert!(report.candidates.is_empty());
    let run_sig = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_RUN_OUTCOMES)
        .expect("run_outcomes signal");
    assert_eq!(run_sig.reason_code.as_deref(), Some("code_scope_unbound"));
    let reg_sig = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_BUILD_TEST_REGRESSIONS)
        .expect("build_test_regressions signal");
    assert_eq!(reg_sig.reason_code.as_deref(), Some("code_scope_unbound"));
}

#[test]
fn korean_recurrence_signatures_stay_distinct_and_dedup_groups() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "docs/ok.md", "# 안내\n최종 수정: 2026-12-20\n");

    let mut input = base_input(dir.path(), ImprovementScope::General);
    input.history_sessions = vec![
        HistorySessionRecord {
            session_id: "s1".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 0,
            issue_key: Some("일정 불일치".to_string()),
            duration_ms: None,
        },
        HistorySessionRecord {
            session_id: "s2".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 0,
            issue_key: Some("일정 불일치".to_string()),
            duration_ms: None,
        },
        HistorySessionRecord {
            session_id: "s3".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 0,
            issue_key: Some("자료 누락".to_string()),
            duration_ms: None,
        },
        HistorySessionRecord {
            session_id: "s4".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 0,
            issue_key: Some("자료 누락".to_string()),
            duration_ms: None,
        },
        HistorySessionRecord {
            session_id: "   ".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 0,
            issue_key: Some("!!!".to_string()),
            duration_ms: None,
        },
    ];

    let report = collect_improvement_signals(&input).expect("korean recurrence report");
    let rec_cands: Vec<&str> = report
        .candidates
        .iter()
        .filter(|c| c.signal_key == SIGNAL_RECURRENCE)
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(rec_cands.len(), 2);
    assert_ne!(rec_cands[0], rec_cands[1]);

    let mut coding = base_input(dir.path(), ImprovementScope::Coding);
    coding.run_outcomes = vec![
        RunOutcomeEntry {
            run_id: "dup-1".to_string(),
            category: "run".to_string(),
            status: "failed".to_string(),
            error_signature: Some("dup_err".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "dup-1".to_string(),
            category: "run".to_string(),
            status: "failed".to_string(),
            error_signature: Some("dup_err".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "dup-2".to_string(),
            category: "run".to_string(),
            status: "failed".to_string(),
            error_signature: Some("dup_err".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "win-1".to_string(),
            category: "run".to_string(),
            status: "failed".to_string(),
            error_signature: Some("win_err".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "win-2".to_string(),
            category: "run".to_string(),
            status: "failed".to_string(),
            error_signature: Some("win_err".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "win-3".to_string(),
            category: "run".to_string(),
            status: "failed".to_string(),
            error_signature: Some("win_err".to_string()),
            retries: 1,
        },
    ];
    let coding_report = collect_improvement_signals(&coding).expect("dedup report");
    let run_cand = coding_report
        .candidates
        .iter()
        .find(|c| c.signal_key == SIGNAL_RUN_OUTCOMES)
        .expect("run_outcomes candidate");
    assert!(run_cand.id.contains("win-err"));
    assert_eq!(run_cand.recurrence_count, 3);
}

#[test]
fn financial_non_ci_tokio_fs_multiline_async_and_single_line_braces() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "src/async_mod.rs",
        "pub async fn ok_async() {\n    let _ = tokio::fs::read_to_string(\"a\").await;\n}\npub async fn noop() {}\npub fn sync_after_noop() {\n    let _ = std::fs::read_to_string(\"b\");\n}\npub async fn multiline(\n    path: &str,\n) -> Result<(), ()> {\n    let _ = std::fs::read_to_string(path);\n    Ok(())\n}\npub fn loop_check() {\n    for _i in 0..1 {}\n    let _ = reqwest::get(\"x\");\n}\n",
    );
    let mut input = base_input(dir.path(), ImprovementScope::Coding);
    input.run_outcomes = vec![
        RunOutcomeEntry {
            run_id: "fin-1".to_string(),
            category: "report".to_string(),
            status: "failed".to_string(),
            error_signature: Some("financial_summary_mismatch".to_string()),
            retries: 1,
        },
        RunOutcomeEntry {
            run_id: "fin-2".to_string(),
            category: "report".to_string(),
            status: "failed".to_string(),
            error_signature: Some("financial_summary_mismatch".to_string()),
            retries: 1,
        },
    ];

    let report = collect_improvement_signals(&input).expect("perf and ci report");
    let reg = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_BUILD_TEST_REGRESSIONS)
        .expect("reg signal");
    assert_eq!(reg.finding_count, 0);

    let perf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_PERFORMANCE)
        .expect("perf signal");
    assert_eq!(perf.metrics.get("blockingIoCount").copied(), Some(1.0));
    assert_eq!(perf.metrics.get("nPlusOneCount").copied(), Some(0.0));
}

#[test]
fn fenced_code_blocks_and_meeting_dates_do_not_trigger_doc_conflicts() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/meeting_1.md",
        "# 주간 회의\n회의일: 2026-12-01\n```md\n# 출시 일정\n최종 수정: 2026-01-01\n```\n",
    );
    write_file(
        dir.path(),
        "docs/meeting_2.md",
        "# 주간 회의\n회의일: 2026-12-08\n~~~\n# 출시 일정\n최종 수정: 2026-05-01\n~~~\n",
    );

    let input = base_input(dir.path(), ImprovementScope::General);
    let report = collect_improvement_signals(&input).expect("doc report");
    let docs_sig = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_STALE_OR_CONFLICTING_DOCS)
        .expect("docs signal");
    assert_eq!(docs_sig.metrics.get("conflictCount").copied(), Some(0.0));
    assert!(report.candidates.is_empty());
}

#[test]
fn shared_budget_and_max_entries_and_offline_html_url_sanitization() {
    let dir = TempDir::new().expect("temp dir");
    for i in 0..10 {
        write_file(dir.path(), &format!("docs/d{i}.md"), "abcdefghij");
    }
    write_file(dir.path(), "src/big.rs", "01234567890123456789");

    let limits = CollectorLimits {
        max_entries: 4,
        max_total_bytes: 25,
        ..CollectorLimits::default()
    };
    let guard = ScopeGuard::new(ImprovementScope::Coding, dir.path(), &[], limits).expect("guard");
    let walk = guard.walk_docs();
    assert!(walk.truncated);

    let mut budget = ByteBudget::new(15);
    let first = &walk.files[0];
    assert!(guard.read_bounded_utf8(first, &mut budget).is_some());
    assert_eq!(budget.remaining(), 5);
    if let Some(second) = walk.files.get(1) {
        assert!(guard.read_bounded_utf8(second, &mut budget).is_none());
    }

    let bad_utf8_path = dir.path().join("docs/bad.md");
    fs::write(&bad_utf8_path, [0xffu8, 0xfe, 0xfd, 0xfc]).expect("write invalid utf8");
    let mut bad_budget = ByteBudget::new(10);
    let bad_file = af_desk_tools::improvement_collectors::scope_guard::ScopeFile {
        rel_path: "docs/bad.md".to_string(),
        abs_path: bad_utf8_path.canonicalize().expect("canon"),
        size_bytes: 4,
    };
    assert!(
        guard
            .read_bounded_utf8(&bad_file, &mut bad_budget)
            .is_none()
    );
    assert_eq!(bad_budget.remaining(), 6);

    let mut html_input = base_input(dir.path(), ImprovementScope::General);
    html_input.project_name = "demo https://evil.example/tracker http://bad.local".to_string();
    html_input.usage_csv = Some("ts,sessionId,turnId,projectId,provider,model,role,inputTokens,outputTokens,cacheReadTokens,cacheWriteTokens,reasoningTokens,reportedCostUsd,costUsd,costSource,source,threadId,turnKind,apiRequestCount,lastContextTokens,cacheWrite5mTokens,cacheWrite1hTokens,idleGapMs,prefixSha256,peakContextTokens,startedAt\n1,s1,t1,p1,prov,m1,assistant,120000,1000,0,0,0,1.2,1.2,reported,api,th-1,normal,1,120000,0,0,1000,aaa,120000,1\n".to_string());
    let report = collect_improvement_signals(&html_input).expect("html report");
    let html = render_offline_html(&report);
    assert!(!html.to_ascii_lowercase().contains("http://"));
    assert!(!html.to_ascii_lowercase().contains("https://"));
    let general_json = serde_json::to_string(&report).expect("general json");
    assert!(!general_json.contains("turns="));
    assert!(!general_json.contains("p90="));
    assert!(!general_json.contains("drops="));
}

#[test]
fn malformed_improvement_input_does_not_leak_raw_samples() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/a.rs", "pub fn ok() {}\n");

    let mut input = base_input(dir.path(), ImprovementScope::Coding);
    input.improvement_input = Some(ImprovementInput {
        schema: "bad-schema/99".to_string(),
        project_id: "p1".to_string(),
        commit: None,
        as_of_ms: AS_OF_MS,
        environment: "test".to_string(),
        input_digest: "invalid".to_string(),
        checks: vec!["tests".to_string()],
        sources: Vec::new(),
        samples: vec![
            ImprovementSample::Tests(TestsSample {
                id: "ts1".to_string(),
                at_ms: AS_OF_MS,
                target: "suite".to_string(),
                evidence_ref: "ref-1".to_string(),
                run_id: "bad-run-1".to_string(),
                seconds: 120.0,
                passed: 0,
                failed: 5,
                ignored: 0,
                exit_code: 1,
            }),
            ImprovementSample::Tests(TestsSample {
                id: "ts2".to_string(),
                at_ms: AS_OF_MS,
                target: "suite".to_string(),
                evidence_ref: "ref-2".to_string(),
                run_id: "bad-run-2".to_string(),
                seconds: 120.0,
                passed: 0,
                failed: 5,
                ignored: 0,
                exit_code: 1,
            }),
        ],
    });

    let report = collect_improvement_signals(&input).expect("malformed improvement input");
    assert!(report.candidates.is_empty());
    assert!(
        report
            .scope_boundary
            .unverified_scope
            .iter()
            .any(|s| s.contains("improvement 입력 검증 실패"))
    );
}

#[test]
fn mixed_unbound_usage_entries_and_csv_cannot_verify_coding_run_outcomes() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/real.rs", "pub fn ok() {}\n");
    write_file(
        dir.path(),
        "docs/note.md",
        "# 안내\n최종 수정: 2026-12-20\n",
    );

    let mut input = base_input(dir.path(), ImprovementScope::Mixed);
    input.code_scope_globs = vec!["src/**".to_string()];
    input.usage_entries = vec![UsageEntryRecord {
        run_id: "unbound-usage-1".to_string(),
        input_tokens: 150_000,
        output_tokens: 1000,
        retries: 3,
        cost_usd: Some(2.0),
    }];
    input.usage_csv = Some("ts,sessionId,turnId,projectId,provider,model,role,inputTokens,outputTokens,cacheReadTokens,cacheWriteTokens,reasoningTokens,reportedCostUsd,costUsd,costSource,source,threadId,turnKind,apiRequestCount,lastContextTokens,cacheWrite5mTokens,cacheWrite1hTokens,idleGapMs,prefixSha256,peakContextTokens,startedAt\n1,s1,t1,p1,prov,m1,assistant,120000,1000,0,0,0,1.2,1.2,reported,api,unbound-csv-1,normal,1,120000,0,0,1000,aaa,120000,1\n".to_string());
    input.extra_candidates = vec![
        make_candidate(
            "spoof-from-usage-entry",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "unbound-usage-1".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "spoof-from-usage-csv",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: "unbound-csv-1".to_string(),
                detail: None,
            }],
        ),
    ];

    let report = collect_improvement_signals(&input).expect("mixed report");
    assert!(report.candidates.is_empty());
    let dropped: BTreeMap<&str, &str> = report
        .dropped_candidates
        .iter()
        .map(|d| (d.id.as_str(), d.reason_code.as_str()))
        .collect();
    assert_eq!(
        dropped.get("spoof-from-usage-entry"),
        Some(&"unverified_evidence")
    );
    assert_eq!(
        dropped.get("spoof-from-usage-csv"),
        Some(&"unverified_evidence")
    );
    let cost_sig = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_COST)
        .expect("cost signal");
    assert_eq!(cost_sig.reason_code.as_deref(), Some("code_scope_unbound"));
}

#[test]
fn general_scope_and_candidates_reject_delegate_af_and_file_line_everywhere() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/ok.rs", "pub fn a() {}\n");
    write_file(
        dir.path(),
        "docs/note.md",
        "# 안내\n최종 수정: 2026-12-20\n",
    );

    let mut general = base_input(dir.path(), ImprovementScope::General);
    let mut bad_action = make_candidate(
        "general-with-delegate-af",
        CandidateScope::General,
        ImpactLevel::High,
        5,
        EvidenceStrength::Strong,
        vec![EvidenceRef {
            kind: EvidenceKind::DocLine,
            reference: "docs/note.md:1".to_string(),
            detail: None,
        }],
    );
    bad_action.action_kind = "delegate-af".to_string();
    general.extra_candidates = vec![bad_action.clone()];

    let general_report = collect_improvement_signals(&general).expect("general report");
    assert!(general_report.candidates.is_empty());
    let general_json = serde_json::to_string(&general_report).expect("json");
    assert!(!general_json.to_ascii_lowercase().contains("delegate-af"));
    assert!(
        !general_report
            .markdown_summary
            .to_ascii_lowercase()
            .contains("delegate-af")
    );
    assert!(
        general_report
            .dropped_candidates
            .iter()
            .any(|d| d.reason_code == "general_project")
    );

    for scope in [ImprovementScope::Mixed, ImprovementScope::Coding] {
        let mut input = base_input(dir.path(), scope);
        if scope == ImprovementScope::Mixed {
            input.code_scope_globs = vec!["src/**".to_string()];
        }
        let mut file_line_general = make_candidate(
            "general-with-file-line",
            CandidateScope::General,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/ok.rs:1".to_string(),
                detail: None,
            }],
        );
        file_line_general.action_kind = "문서 수정 초안".to_string();
        input.extra_candidates = vec![bad_action.clone(), file_line_general];

        let report = collect_improvement_signals(&input).expect("report");
        assert!(report.candidates.is_empty());
        let dropped: BTreeMap<&str, &str> = report
            .dropped_candidates
            .iter()
            .map(|d| (d.id.as_str(), d.reason_code.as_str()))
            .collect();
        assert_eq!(
            dropped.get("general-with-delegate-af"),
            Some(&"invalid_signal_scope")
        );
        assert_eq!(
            dropped.get("general-with-file-line"),
            Some(&"invalid_signal_scope")
        );
    }
}

#[test]
fn zero_max_total_bytes_fails_closed_for_evidence_verification() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/ok.rs", "pub fn a() {}\npub fn b() {}\n");
    write_file(
        dir.path(),
        "docs/note.md",
        "# 안내\n최종 수정: 2026-12-20\n",
    );

    let zero_limits = CollectorLimits {
        max_total_bytes: 0,
        ..CollectorLimits::default()
    };
    let guard = ScopeGuard::new(
        ImprovementScope::Coding,
        dir.path(),
        &[],
        zero_limits.clone(),
    )
    .expect("guard");
    let mut zero_budget = ByteBudget::new(0);
    assert!(!guard.verify_file_line_exists("src/ok.rs", 1, &mut zero_budget));
    assert!(!guard.verify_file_line_exists("docs/note.md", 1, &mut zero_budget));

    let mut input = base_input(dir.path(), ImprovementScope::Coding);
    input.limits = zero_limits;
    input.extra_candidates = vec![
        make_candidate(
            "code-line-1",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/ok.rs:1".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "code-line-2",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/ok.rs:2".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "doc-line-1",
            CandidateScope::General,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::DocLine,
                reference: "docs/note.md:1".to_string(),
                detail: None,
            }],
        ),
    ];

    let report = collect_improvement_signals(&input).expect("zero budget report");
    assert!(report.candidates.is_empty());
    let dropped: BTreeMap<&str, &str> = report
        .dropped_candidates
        .iter()
        .map(|d| (d.id.as_str(), d.reason_code.as_str()))
        .collect();
    assert_eq!(dropped.get("code-line-1"), Some(&"unverified_evidence"));
    assert_eq!(dropped.get("code-line-2"), Some(&"unverified_evidence"));
    assert_eq!(dropped.get("doc-line-1"), Some(&"unverified_evidence"));

    let mut tight = base_input(dir.path(), ImprovementScope::Coding);
    tight.code_scope_globs = vec!["src/**".to_string()];
    tight.limits = CollectorLimits {
        max_total_bytes: 28,
        ..CollectorLimits::default()
    };
    tight.extra_candidates = vec![
        make_candidate(
            "cached-1",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/ok.rs:1".to_string(),
                detail: None,
            }],
        ),
        make_candidate(
            "cached-2",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/ok.rs:2".to_string(),
                detail: None,
            }],
        ),
    ];
    let tight_report = collect_improvement_signals(&tight).expect("tight budget report");
    let tight_ids: Vec<&str> = tight_report
        .candidates
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(tight_ids, vec!["cached-1", "cached-2"]);
}

#[test]
fn file_line_requires_real_code_extension_under_scope_globs() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/readme.md", "# 메모\n");
    write_file(dir.path(), "src/notes.txt", "plain text\n");
    write_file(dir.path(), "src/data.json", "{}\n");
    write_file(dir.path(), "src/old.bak", "old\n");
    write_file(dir.path(), "src/real.rs", "pub fn ok() {}\n");

    let mixed_guard = ScopeGuard::new(
        ImprovementScope::Mixed,
        dir.path(),
        &["src/**".to_string()],
        CollectorLimits::default(),
    )
    .expect("mixed guard");
    assert!(!mixed_guard.allows_code_file("src/readme.md"));
    assert!(!mixed_guard.allows_code_file("src/notes.txt"));
    assert!(!mixed_guard.allows_code_file("src/data.json"));
    assert!(!mixed_guard.allows_code_file("src/old.bak"));
    assert!(mixed_guard.allows_code_file("src/real.rs"));

    for scope in [ImprovementScope::Mixed, ImprovementScope::Coding] {
        let mut input = base_input(dir.path(), scope);
        input.code_scope_globs = vec!["src/**".to_string()];
        let mut md_cand = make_candidate(
            "md-in-src",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/readme.md:1".to_string(),
                detail: None,
            }],
        );
        md_cand.signal_key = SIGNAL_ARCHITECTURE_BOUNDARIES.to_string();
        let mut txt_cand = make_candidate(
            "txt-in-src",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/notes.txt:1".to_string(),
                detail: None,
            }],
        );
        txt_cand.signal_key = SIGNAL_ARCHITECTURE_BOUNDARIES.to_string();
        let mut json_cand = make_candidate(
            "json-in-src",
            CandidateScope::Coding,
            ImpactLevel::High,
            5,
            EvidenceStrength::Strong,
            vec![EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: "src/data.json:1".to_string(),
                detail: None,
            }],
        );
        json_cand.signal_key = SIGNAL_ARCHITECTURE_BOUNDARIES.to_string();
        input.extra_candidates = vec![md_cand, txt_cand, json_cand];

        let report = collect_improvement_signals(&input).expect("report");
        assert!(
            report
                .candidates
                .iter()
                .all(|c| !matches!(c.id.as_str(), "md-in-src" | "txt-in-src" | "json-in-src"))
        );
        assert!(
            report
                .candidates
                .iter()
                .any(|c| c.id == "coding-unused-code-artifacts")
        );
        let dropped: BTreeMap<&str, &str> = report
            .dropped_candidates
            .iter()
            .map(|d| (d.id.as_str(), d.reason_code.as_str()))
            .collect();
        assert_eq!(dropped.get("md-in-src"), Some(&"outside_code_scope"));
        assert_eq!(dropped.get("txt-in-src"), Some(&"outside_code_scope"));
        assert_eq!(dropped.get("json-in-src"), Some(&"outside_code_scope"));
    }
}

#[test]
fn doc_date_conflict_evidence_picks_actual_differing_dates() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "docs/a.md",
        "# 일정\n기준일: 2026-10-01\n기준일: 2026-11-15\n",
    );
    write_file(dir.path(), "docs/b.md", "# 일정\n기준일: 2026-10-01\n");

    let input = base_input(dir.path(), ImprovementScope::General);
    let report = collect_improvement_signals(&input).expect("doc conflict report");
    let conflict = report
        .candidates
        .iter()
        .find(|c| c.id == "general-doc-date-conflict")
        .expect("conflict candidate");
    let refs: BTreeSet<&str> = conflict
        .evidence
        .iter()
        .map(|e| e.reference.as_str())
        .collect();
    assert!(refs.contains("docs/a.md:3"), "got refs: {refs:?}");
    assert!(refs.contains("docs/b.md:2"), "got refs: {refs:?}");
    let details: Vec<&str> = conflict
        .evidence
        .iter()
        .filter_map(|e| e.detail.as_deref())
        .collect();
    assert!(details.iter().any(|d| d.contains("2026-11-15")));
    assert!(details.iter().any(|d| d.contains("2026-10-01")));
}

#[test]
fn duplicate_failed_session_id_does_not_promote_to_strong() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "docs/ok.md", "# 안내\n최종 수정: 2026-12-20\n");

    let mut input = base_input(dir.path(), ImprovementScope::General);
    input.history_sessions = vec![
        HistorySessionRecord {
            session_id: "dup-sess".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 1,
            issue_key: Some("same".to_string()),
            duration_ms: None,
        },
        HistorySessionRecord {
            session_id: "dup-sess".to_string(),
            status: "failed".to_string(),
            retry_count: 1,
            unresolved_questions: 1,
            issue_key: Some("same".to_string()),
            duration_ms: None,
        },
    ];
    let report = collect_improvement_signals(&input).expect("dup session report");
    let wf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_WORKFLOW_FRICTION)
        .expect("workflow friction signal");
    assert_eq!(wf.metrics.get("frictionSessionCount").copied(), Some(1.0));
    assert_eq!(
        wf.metrics.get("unresolvedQuestionCount").copied(),
        Some(1.0)
    );
    assert!(report.candidates.is_empty());

    input.history_sessions[0].unresolved_questions = 2;
    input.history_sessions[1].unresolved_questions = 2;
    let worth_report = collect_improvement_signals(&input).expect("worth report");
    let wf_cand = worth_report
        .candidates
        .iter()
        .find(|c| c.id == "general-workflow-friction")
        .expect("workflow candidate");
    assert_eq!(wf_cand.evidence_strength, EvidenceStrength::WorthExploring);
}

#[test]
fn brace_tracking_ignores_comments_and_literals_and_async_std_not_blocking() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "src/lex_cases.rs",
        "pub async fn literal_braces() {\n    let _ = \"}\";\n    let _ = std::fs::read_to_string(\"a\");\n}\npub async fn comment_braces() {\n    // }\n    /* } */\n    let _ = std::fs::read_to_string(\"b\");\n}\npub async fn open_in_string() {\n    let _ = \"{\";\n    let _ = '{';\n}\npub fn after_sync() {\n    let _ = std::fs::read_to_string(\"c\");\n}\npub async fn async_std_ok() {\n    let _ = async_std::fs::read_to_string(\"d\");\n    let _ = async_std::thread::sleep(std::time::Duration::from_millis(1));\n}\npub async fn bare_fs() {\n    let _ = fs::read_to_string(\"e\");\n}\npub async fn root_std_fs() {\n    let _ = ::std::fs::read_to_string(\"f\");\n}\n",
    );

    let input = base_input(dir.path(), ImprovementScope::Coding);
    let report = collect_improvement_signals(&input).expect("perf report");
    let perf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_PERFORMANCE)
        .expect("perf signal");
    assert_eq!(perf.metrics.get("blockingIoCount").copied(), Some(4.0));
}

#[test]
fn doc_date_conflict_large_same_date_and_cross_doc_cases() {
    let same_date_dir = TempDir::new().expect("same date dir");
    let mut doc_a = String::from("# 일정\n");
    for _ in 0..8000 {
        doc_a.push_str("기준일: 2026-10-01\n");
    }
    let mut doc_b = String::from("# 일정\n");
    for _ in 0..2000 {
        doc_b.push_str("기준일: 2026-10-01\n");
    }
    write_file(same_date_dir.path(), "docs/a.md", &doc_a);
    write_file(same_date_dir.path(), "docs/b.md", &doc_b);
    let same_report =
        collect_improvement_signals(&base_input(same_date_dir.path(), ImprovementScope::General))
            .expect("same date report");
    assert!(
        same_report
            .candidates
            .iter()
            .all(|c| c.id != "general-doc-date-conflict")
    );

    let direct_dir = TempDir::new().expect("direct conflict dir");
    write_file(
        direct_dir.path(),
        "docs/a.md",
        "# 일정\n기준일: 2026-10-01\n",
    );
    write_file(
        direct_dir.path(),
        "docs/b.md",
        "# 일정\n기준일: 2026-12-01\n",
    );
    let direct_report =
        collect_improvement_signals(&base_input(direct_dir.path(), ImprovementScope::General))
            .expect("direct conflict report");
    let direct_conflict = direct_report
        .candidates
        .iter()
        .find(|c| c.id == "general-doc-date-conflict")
        .expect("direct conflict candidate");
    let direct_refs: BTreeSet<&str> = direct_conflict
        .evidence
        .iter()
        .map(|e| e.reference.as_str())
        .collect();
    assert!(direct_refs.contains("docs/a.md:2"));
    assert!(direct_refs.contains("docs/b.md:2"));

    let second_date_dir = TempDir::new().expect("second date dir");
    let mut long_a = doc_a;
    long_a.push_str("기준일: 2026-11-15\n");
    write_file(second_date_dir.path(), "docs/a.md", &long_a);
    write_file(
        second_date_dir.path(),
        "docs/b.md",
        "# 일정\n기준일: 2026-10-01\n",
    );
    let second_report = collect_improvement_signals(&base_input(
        second_date_dir.path(),
        ImprovementScope::General,
    ))
    .expect("second date conflict report");
    let second_conflict = second_report
        .candidates
        .iter()
        .find(|c| c.id == "general-doc-date-conflict")
        .expect("second date conflict candidate");
    let second_refs: BTreeSet<&str> = second_conflict
        .evidence
        .iter()
        .map(|e| e.reference.as_str())
        .collect();
    assert!(second_refs.contains("docs/a.md:8002"));
    assert!(second_refs.contains("docs/b.md:2"));
}

#[test]
fn mixed_cost_is_ok_when_valid_scoped_record_exists_alongside_unbound() {
    let dir = TempDir::new().expect("temp dir");
    write_file(dir.path(), "src/real.rs", "pub fn ok() {}\n");
    write_file(
        dir.path(),
        "docs/note.md",
        "# 안내\n최종 수정: 2026-12-20\n",
    );

    let mut input = base_input(dir.path(), ImprovementScope::Mixed);
    input.code_scope_globs = vec!["src/**".to_string()];
    input.usage_entries = vec![
        UsageEntryRecord {
            run_id: "unbound-usage-1".to_string(),
            input_tokens: 150_000,
            output_tokens: 1000,
            retries: 3,
            cost_usd: Some(2.0),
        },
        UsageEntryRecord {
            run_id: "src/real.rs:1".to_string(),
            input_tokens: 100,
            output_tokens: 50,
            retries: 0,
            cost_usd: Some(0.01),
        },
    ];

    let report = collect_improvement_signals(&input).expect("mixed cost report");
    let cost_sig = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_COST)
        .expect("cost signal");
    assert_eq!(cost_sig.status, SignalStatus::Ok);
    assert_eq!(cost_sig.reason_code, None);
    assert_eq!(cost_sig.finding_count, 0);
    assert_eq!(cost_sig.metrics.get("totalTokens").copied(), Some(150.0));
}

#[test]
fn js_ts_single_quoted_strings_do_not_corrupt_brace_depth() {
    let dir = TempDir::new().expect("temp dir");
    for ext in ["js", "ts", "jsx", "tsx", "mjs", "cjs"] {
        let rel = format!("src/case_{ext}.{ext}");
        write_file(
            dir.path(),
            &rel,
            "async function run() {\n    const s = 'end \\' }';\n    readFileSync('a');\n}\nfunction after() {\n    readFileSync('b');\n}\n",
        );
    }
    write_file(
        dir.path(),
        "src/lifetime.rs",
        "pub async fn with_life<'a>(x: &'a str) -> &'a str {\n    let _ = std::fs::read_to_string(x);\n    x\n}\n",
    );

    let input = base_input(dir.path(), ImprovementScope::Coding);
    let report = collect_improvement_signals(&input).expect("js/ts lex report");
    let perf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_PERFORMANCE)
        .expect("perf signal");
    assert_eq!(perf.metrics.get("blockingIoCount").copied(), Some(7.0));
}

#[test]
fn js_ts_quote_state_does_not_leak_across_newlines_or_regex_literals() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "src/regex_case.ts",
        "export async function run(path: string) {\n  const quote = /'/g;\n  const data = readFileSync(path);\n  return data;\n}\n",
    );
    write_file(
        dir.path(),
        "src/regex_same_line.js",
        "export async function run(path) {\n  const quote = /'/g; const data = readFileSync(path);\n  return data;\n}\n",
    );
    write_file(
        dir.path(),
        "src/jsx_apostrophe.tsx",
        "export async function View(path: string) {\n  const label = <span>Don't</span>;\n  const data = readFileSync(path);\n  return label;\n}\n",
    );
    write_file(
        dir.path(),
        "src/jsx_apostrophe_js.jsx",
        "export async function View(path) {\n  const label = <span>Don't</span>;\n  const data = readFileSync(path);\n  return label;\n}\n",
    );
    write_file(
        dir.path(),
        "src/brace_in_single_quote.ts",
        "export async function run(path: string) {\n  const s = 'end }';\n  const data = readFileSync(path);\n  return data;\n}\n",
    );
    write_file(
        dir.path(),
        "src/continued_quote.ts",
        "export async function run(path: string) {\n  const s = 'start \\\nend }';\n  const data = readFileSync(path);\n  return data;\n}\n",
    );
    write_file(
        dir.path(),
        "src/unclosed_double_quote.js",
        "export async function run(path) {\n  const s = \"oops\n  const data = readFileSync(path);\n  return data;\n}\n",
    );

    let input = base_input(dir.path(), ImprovementScope::Coding);
    let report = collect_improvement_signals(&input).expect("js/ts newline quote report");
    let perf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_PERFORMANCE)
        .expect("perf signal");
    assert_eq!(perf.metrics.get("blockingIoCount").copied(), Some(7.0));
}

#[test]
fn js_ts_same_line_apostrophe_division_and_jsx_close_do_not_hide_blocking_io() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "src/jsx_apostrophe_same_line.tsx",
        "export async function View(path: string) {\n  const label = <span>Don't</span>; readFileSync(path);\n  readFileSync(path);\n  return label;\n}\n",
    );
    write_file(
        dir.path(),
        "src/line_start_division.ts",
        "export async function run(total: number, path: string) {\n  const avg = total\n / readFileSync(path).length / 2;\n  return avg;\n}\n",
    );
    write_file(
        dir.path(),
        "src/jsx_string_prop_self_close.tsx",
        "export async function View(path: string, ok: boolean) {\n  const el = <Icon name=\"x\" />{ok && <span>hi</span>};\n  readFileSync(path);\n  return el;\n}\n",
    );
    write_file(
        dir.path(),
        "src/jsx_expr_prop_self_close.tsx",
        "export async function View(path: string, ok: boolean) {\n  const el = <Icon size={16} />{ok && <span>hi</span>};\n  readFileSync(path);\n  return el;\n}\n",
    );

    let input = base_input(dir.path(), ImprovementScope::Coding);
    let report = collect_improvement_signals(&input).expect("js/ts r3 lex report");
    let perf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_PERFORMANCE)
        .expect("perf signal");
    assert_eq!(perf.metrics.get("blockingIoCount").copied(), Some(5.0));
}

#[test]
fn js_ts_multiline_regex_and_division_across_lines_preserve_blocking_io() {
    let dir = TempDir::new().expect("temp dir");
    write_file(
        dir.path(),
        "src/multiline_regex.ts",
        "export async function run(path: string) {\n  const re =\n  /[}]/;\n  readFileSync(path);\n  return re;\n}\n",
    );
    write_file(
        dir.path(),
        "src/multiline_regex_after_comment.js",
        "export async function run(path) {\n  const re =\n  // keep previous regex state\n  /[}]/;\n  readFileSync(path);\n  return re;\n}\n",
    );
    write_file(
        dir.path(),
        "src/multiline_division.ts",
        "export async function run(total: number, path: string) {\n  const avg = total\n  / readFileSync(path).length / 2;\n  return avg;\n}\n",
    );
    write_file(
        dir.path(),
        "src/multiline_division_after_keyword_prop.ts",
        "export async function run(obj: { return: number }, path: string) {\n  const avg2 = obj.return\n  / readFileSync(path).length / 2;\n  return avg2;\n}\n",
    );
    write_file(
        dir.path(),
        "src/multiline_division_after_regex.ts",
        "export async function run(path: string) {\n  const x = /a/\n  / readFileSync(path).length / 2;\n  return x;\n}\n",
    );
    write_file(
        dir.path(),
        "src/multiline_division_after_multiline_member_keyword.ts",
        "export async function run(obj: { return: number }, path: string) {\n  const avg3 = obj.\n  return\n  / readFileSync(path).length / 2;\n  return avg3;\n}\n",
    );
    write_file(
        dir.path(),
        "src/same_line_division_after_multiline_member_keyword.ts",
        "export async function run(obj: { return: number }, path: string) {\n  const avg4 = obj.\n  return / readFileSync(path).length / 2;\n  return avg4;\n}\n",
    );
    write_file(
        dir.path(),
        "src/spread_typeof_regex.ts",
        "export async function run(path: string) {\n  const spread = [...typeof /readFileSync(path)/];\n  return spread;\n}\n",
    );

    let input = base_input(dir.path(), ImprovementScope::Coding);
    let report = collect_improvement_signals(&input).expect("js/ts multiline regex report");
    let perf = report
        .signals
        .iter()
        .find(|s| s.key == SIGNAL_PERFORMANCE)
        .expect("perf signal");
    assert_eq!(perf.metrics.get("blockingIoCount").copied(), Some(7.0));
}
