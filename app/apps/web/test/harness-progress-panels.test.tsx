import {
  HARNESS_PROGRESS_SCHEMA_VERSION,
  type HarnessRunProgressSnapshot,
  QA_EVIDENCE_SCHEMA_VERSION,
  type QaEvidenceRecord,
} from "@codeden/contracts";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { HarnessProgressPanel, QaEvidencePanel } from "../src/components/harness-progress";

const TS = "2026-11-25T04:30:00.000Z";
const SHA40 = "a".repeat(40);
const SHA64 = "b".repeat(64);

function makeCodexSnapshot(): HarnessRunProgressSnapshot {
  return {
    schema: HARNESS_PROGRESS_SCHEMA_VERSION,
    runId: "run-codex-ui",
    projectId: "proj-1",
    cardKey: "card:1",
    provider: "codex",
    adapter: "codex_app_server",
    providerVersion: "0.171.0",
    providerSessionId: "thr-1",
    epoch: 1,
    connected: true,
    supportState: "supported",
    readOnly: true,
    managedRun: {
      runId: "run-codex-ui",
      projectId: "proj-1",
      cardKey: "card:1",
      cardState: "WORKING",
      desired: "live",
      runDoneVerified: false,
      capacityCounted: 1,
      attempt: { task: "t1", n: 1 },
    },
    plan: {
      supportState: "supported",
      authoritativeEmpty: false,
      planId: null,
      turnId: "turn-1",
      replacementMode: "whole_list",
      completedCount: 2,
      totalCount: 2,
      phases: [
        {
          phaseId: "phase-1",
          title: "Phase 1 · Design",
          completedCount: 1,
          totalCount: 1,
          active: false,
          items: [{ itemId: null, label: "Read spec", status: "completed" }],
        },
        {
          phaseId: "phase-2",
          title: "Phase 2 · Verify",
          completedCount: 1,
          totalCount: 1,
          active: true,
          items: [{ itemId: null, label: "Check gates", status: "completed" }],
        },
      ],
      lastObservedAt: TS,
    },
    children: {
      supportState: "supported",
      authoritativeEmpty: false,
      runningCount: 3,
      unconfirmedCount: 2,
      previousConnectionCount: 0,
      entries: [
        {
          key: "k1",
          childId: "child-run-1",
          shortIdTag: "ld-run-1",
          displayName: "Worker",
          role: "coder",
          status: "running",
          observedRunning: true,
          identityScope: "session_stable",
          epoch: 1,
          firstObservedSeq: 0,
          firstObservedAt: TS,
          lastObservedAt: TS,
          providerVersion: "0.171.0",
          parentId: null,
          depth: 1,
          spawnRequestOnly: false,
        },
        {
          key: "k2",
          childId: "child-run-2",
          shortIdTag: "ld-run-2",
          displayName: "Worker",
          role: "tester",
          status: "running",
          observedRunning: true,
          identityScope: "session_stable",
          epoch: 1,
          firstObservedSeq: 1,
          firstObservedAt: TS,
          lastObservedAt: TS,
          providerVersion: "0.171.0",
          parentId: null,
          depth: 1,
          spawnRequestOnly: false,
        },
        {
          key: "k3",
          childId: "child-run-3",
          shortIdTag: "ld-run-3",
          displayName: "Reviewer",
          role: "audit",
          status: "running",
          observedRunning: true,
          identityScope: "session_stable",
          epoch: 1,
          firstObservedSeq: 2,
          firstObservedAt: TS,
          lastObservedAt: TS,
          providerVersion: "0.171.0",
          parentId: null,
          depth: 1,
          spawnRequestOnly: false,
        },
        {
          key: "k4",
          childId: "child-disc-4",
          shortIdTag: "d-disc-4",
          displayName: "Spawned Helper",
          role: null,
          status: "discovered",
          observedRunning: false,
          identityScope: "session_stable",
          epoch: 1,
          firstObservedSeq: 3,
          firstObservedAt: TS,
          lastObservedAt: TS,
          providerVersion: "0.171.0",
          parentId: null,
          depth: 1,
          spawnRequestOnly: true,
        },
        {
          key: "k5",
          childId: "child-unk-5",
          shortIdTag: "ld-unk-5",
          displayName: "Unknown Helper",
          role: null,
          status: "unknown",
          observedRunning: false,
          identityScope: "session_stable",
          epoch: 1,
          firstObservedSeq: 4,
          firstObservedAt: TS,
          lastObservedAt: TS,
          providerVersion: "0.171.0",
          parentId: null,
          depth: 1,
          spawnRequestOnly: false,
        },
      ],
      lastObservedAt: TS,
    },
    compositeModel: null,
    lastObservedAt: TS,
    droppedSensitiveFieldCount: 0,
  };
}

function makeAgyExternalSnapshot(): HarnessRunProgressSnapshot {
  return {
    schema: HARNESS_PROGRESS_SCHEMA_VERSION,
    runId: "run-agy-ext",
    projectId: "proj-1",
    cardKey: "card:agy",
    provider: "agy",
    adapter: "external_only",
    providerVersion: null,
    providerSessionId: null,
    epoch: 1,
    connected: false,
    supportState: "external_only_policy",
    readOnly: true,
    managedRun: {
      runId: "run-agy-ext",
      projectId: "proj-1",
      cardKey: "card:agy",
      cardState: "IDLE",
      desired: "live",
      runDoneVerified: false,
      capacityCounted: 0,
      attempt: null,
    },
    plan: {
      supportState: "external_only_policy",
      authoritativeEmpty: false,
      planId: null,
      turnId: null,
      replacementMode: "whole_list",
      completedCount: null,
      totalCount: null,
      phases: [],
      lastObservedAt: null,
    },
    children: {
      supportState: "external_only_policy",
      authoritativeEmpty: false,
      runningCount: null,
      unconfirmedCount: 0,
      previousConnectionCount: 0,
      entries: [],
      lastObservedAt: null,
    },
    compositeModel: {
      requestedModel: "gemini-pro-orchestrator",
      isCompositeOrchestrator: true,
      independentReviewSlotsSatisfied: 0,
      effortEditable: false,
    },
    lastObservedAt: null,
    droppedSensitiveFieldCount: 0,
  };
}

function makeQaRecords(): QaEvidenceRecord[] {
  return [
    {
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      evidenceId: "qa-android-1",
      projectId: "proj-game",
      runId: "run-1",
      layer: "android_qa_observation",
      hostCli: "codex",
      externalManualHandoff: true,
      submittedBy: "desktop_owner:local-human",
      submittedAt: TS,
      build: {
        platform: "android",
        packageName: "com.example.lowpoly",
        sourceCommitSha: SHA40,
        artifactSha256: SHA64,
        versionCode: 12,
        versionName: "1.0.12",
        buildVariant: "internal_test",
        producer: "play-internal",
      },
      device: {
        deviceAlias: "pixel-lab-01",
        deviceSerialHash: SHA64,
        dedicatedTestDevice: true,
        dedicatedTestAccount: true,
        notificationsDisabled: true,
        preCaptureConsentRecorded: true,
        screenWidthPx: 1080,
        screenHeightPx: 2400,
        resetAfterRunStatus: "pending_human_reset",
      },
      triage: null,
      transitions: [],
      staticPreflight: null,
      manualVerification: null,
      storeDecision: null,
      artifacts: [
        {
          artifactId: "art-strip",
          kind: "moru_record_frames_png_strip",
          relativePath: "qa/frames.png",
          mimeType: "image/png",
          sha256: SHA64,
          sizeBytes: 2048,
          capturedAt: TS,
          humanExportApproved: false,
          frameCount: 12,
          durationSec: 6,
          fps: 2,
        },
        {
          artifactId: "art-gfx",
          kind: "moru_perf_gfxinfo_json",
          relativePath: "qa/gfxinfo.json",
          mimeType: "application/json",
          sha256: SHA64,
          sizeBytes: 512,
          capturedAt: TS,
          humanExportApproved: true,
        },
      ],
      unverifiedScopeNote: null,
      verdict: {
        status: "observed_valid",
        reasons: ["Device QA observation recorded"],
        blockingAndIncompleteCoexist: false,
        isStoreApproval: false,
        isAfRunDone: false,
        isM6ObserveGate: false,
      },
    },
    {
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      evidenceId: "qa-static-1",
      projectId: "proj-game",
      runId: "run-1",
      layer: "static_preflight",
      hostCli: "manual_external",
      externalManualHandoff: true,
      submittedBy: "desktop_owner:local-human",
      submittedAt: TS,
      build: {
        platform: "android",
        packageName: "com.example.lowpoly",
        sourceCommitSha: SHA40,
        artifactSha256: SHA64,
        versionCode: 12,
        versionName: "1.0.12",
        buildVariant: "release",
        producer: "ci",
      },
      device: null,
      triage: null,
      transitions: [],
      staticPreflight: {
        toolName: "app-store-compliance-guard",
        toolVersion: "45248a7",
        invocationMode: "standalone_guard",
        appDirId: "android",
        expectedPlatform: "android",
        actualPlatform: "android",
        exitCode: 2,
        blockingCount: 1,
        highSeverityRemaining: 1,
        uncheckedCount: 2,
        exceptionCount: 0,
        coverageComplete: false,
        executedAt: TS,
        excludeFromModelMemoryAndRag: true,
      },
      manualVerification: null,
      storeDecision: null,
      artifacts: [],
      unverifiedScopeNote: null,
      verdict: {
        status: "blocked_or_incomplete",
        reasons: ["Blocking issues found (1)", "Incomplete scan coverage (unchecked: 2)"],
        blockingAndIncompleteCoexist: true,
        isStoreApproval: false,
        isAfRunDone: false,
        isM6ObserveGate: false,
      },
    },
  ];
}

describe("HarnessProgressPanel & QaEvidencePanel", () => {
  it("renders separate managed run completion, collapsible plan phases, and first 3 subagents with expand toggle", () => {
    render(<HarnessProgressPanel snapshot={makeCodexSnapshot()} />);

    expect(screen.getByTestId("managed-run-completion-badge").textContent).toContain("미완료");
    expect(screen.getByTestId("managed-capacity-badge").textContent).toContain("관리 슬롯 1");
    expect(screen.getByTestId("plan-not-run-done-notice").textContent).toContain("최종 완료 검증");
    expect(screen.getByText("Check gates")).toBeTruthy();
    expect(screen.queryByText("Read spec")).toBeNull();

    fireEvent.click(screen.getByTestId("plan-phase-toggle-phase-1"));
    expect(screen.getByText("Read spec")).toBeTruthy();

    expect(screen.getByTestId("subagents-header").textContent).toContain(
      "실행 확인 3 · 상태 미확인 2",
    );
    expect(screen.getByTestId("subagent-row-child-run-1")).toBeTruthy();
    expect(screen.queryByTestId("subagent-row-child-disc-4")).toBeNull();

    fireEvent.click(screen.getByTestId("subagents-expand-toggle"));
    expect(screen.getByTestId("subagent-row-child-disc-4")).toBeTruthy();
    expect(screen.getByTestId("subagent-row-child-unk-5")).toBeTruthy();

    fireEvent.click(screen.getByTestId("subagent-row-child-run-1"));
    expect(screen.getByTestId("subagent-detail-child-run-1").textContent).toContain("child-run-1");
  });

  it("renders consumer agy as policy external-only with composite model config note and zero live counts", () => {
    render(<HarnessProgressPanel snapshot={makeAgyExternalSnapshot()} />);

    expect(screen.getByTestId("harness-support-state").textContent).toContain("정책상 외부 전용");
    expect(screen.getByTestId("external-only-notice")).toBeTruthy();
    expect(screen.getByTestId("composite-model-meta").textContent).toContain(
      "gemini-pro-orchestrator",
    );
    expect(screen.getByTestId("composite-model-meta").textContent).toContain("독립 리뷰 0");
    expect(screen.queryByTestId("harness-subagents-section")).toBeNull();
  });

  it("renders QaEvidencePanel with non-approval disclaimer, Moru framing notes, dual blocking+incomplete badges, and layer filtering", () => {
    render(<QaEvidencePanel records={makeQaRecords()} />);

    expect(screen.getByTestId("qa-non-approval-disclaimer").textContent).toContain(
      "최종 완료 검증",
    );
    expect(screen.getByText("PNG 프레임 모음 (영상 아님)")).toBeTruthy();
    expect(screen.getByText("패키지 gfxinfo 집계 (GPU 전체 추적 아님)")).toBeTruthy();
    expect(screen.getByTestId("qa-coexist-qa-static-1").textContent).toContain("차단 발견");
    expect(screen.getByTestId("qa-coexist-qa-static-1").textContent).toContain("범위 불완전");

    fireEvent.click(screen.getByTestId("qa-layer-filter-static_preflight"));
    expect(screen.queryByTestId("qa-evidence-card-qa-android-1")).toBeNull();
    expect(screen.getByTestId("qa-evidence-card-qa-static-1")).toBeTruthy();
  });

  it("never styles or labels an observation as an approval", () => {
    render(<QaEvidencePanel records={makeQaRecords()} />);

    const verdict = screen.getByTestId("qa-verdict-qa-android-1");
    expect(verdict.textContent).toBe("관찰 기록됨 · 승인 아님");
    expect(screen.getByText("반출 허용으로 제출됨")).toBeTruthy();
    expect(screen.getByTestId("qa-evidence-panel").innerHTML).not.toContain("status-done");
  });

  it("shows the manual check target apart from the submitted build", () => {
    const [base] = makeQaRecords();
    if (!base) throw new Error("missing sample record");
    const manual = (
      evidenceId: string,
      targetBuildSha: string | null,
      targetBuildArtifactSha256: string | null,
    ): QaEvidenceRecord => ({
      ...base,
      evidenceId,
      layer: "manual_verification",
      device: null,
      artifacts: [],
      manualVerification: {
        checkKind: "in_app_account_deletion",
        checkedAt: TS,
        targetBuildSha,
        targetBuildArtifactSha256,
        declarationVersion: null,
        deviceAlias: null,
        webUrl: null,
        verifiedByHuman: true,
        summary: "Checked another build",
      },
    });
    render(
      <QaEvidencePanel
        records={[
          ...makeQaRecords(),
          manual("qa-manual-1", "c".repeat(40), null),
          manual("qa-manual-2", null, "d".repeat(64)),
        ]}
      />,
    );

    expect(screen.getByTestId("qa-evidence-card-qa-manual-1").textContent).toContain(
      `제출된 소스 커밋: ${SHA40.slice(0, 12)}`,
    );
    const first = screen.getByTestId("qa-manual-target-qa-manual-1");
    expect(first.textContent).toContain(`커밋 ${"c".repeat(12)} · 산출물 없음`);
    expect(first.textContent).toContain("제출 빌드가 확인됐다는 뜻이 아닙니다");
    expect(screen.getByTestId("qa-manual-target-qa-manual-2").textContent).toContain(
      `커밋 없음 · 산출물 ${"d".repeat(12)}`,
    );
    expect(screen.queryByTestId("qa-manual-target-qa-android-1")).toBeNull();
  });

  it("separates an empty layer from an empty list and says when older rows are cut off", () => {
    const view = render(<QaEvidencePanel records={makeQaRecords()} />);
    fireEvent.click(screen.getByTestId("qa-layer-filter-store_decision"));
    expect(screen.getByText("이 계층에 등록된 자료가 없습니다.")).toBeTruthy();
    expect(screen.queryByTestId("qa-evidence-limit-notice")).toBeNull();
    view.unmount();

    const [base] = makeQaRecords();
    if (!base) throw new Error("missing sample record");
    const records = Array.from({ length: 500 }, (_, index) => ({
      ...base,
      evidenceId: `qa-many-${index}`,
      artifacts: [],
    }));
    const below = render(<QaEvidencePanel records={records.slice(1)} />);
    expect(screen.queryByTestId("qa-evidence-limit-notice")).toBeNull();
    below.unmount();
    render(<QaEvidencePanel records={records} />);
    expect(screen.getByTestId("qa-evidence-limit-notice").textContent).toContain(
      "더 오래된 자료는 이 목록에 없습니다",
    );
  });
});
