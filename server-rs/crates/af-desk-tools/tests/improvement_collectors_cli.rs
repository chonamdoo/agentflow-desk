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
};
use af_desk_tools::improvement_collectors::universal_signals::{
    SIGNAL_BROKEN_INTERNAL_LINKS, SIGNAL_MISSING_NEXT_ACTIONS, SIGNAL_STALE_OR_CONFLICTING_DOCS,
    SIGNAL_WORKFLOW_FRICTION,
};
use af_desk_tools::improvement_collectors::{
    BacklogItemRecord, CandidateScope, CollectorLimits, EffortLevel, EvidenceKind, EvidenceRef,
    EvidenceStrength, HistorySessionRecord, ImpactLevel, ImprovementCollectorInput,
    ImprovementCollectorReport, ImprovementScope, RawCandidate, RunOutcomeEntry, UsageEntryRecord,
    collect_improvement_signals,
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
        signal_key: "synthetic".to_string(),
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
            .any(|d| d.id == "injected-coding" && d.reason_code == "general_project")
    );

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
