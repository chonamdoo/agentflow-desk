import { QA_EVIDENCE_SCHEMA_VERSION, type QaEvidenceRecord } from "@codeden/contracts";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { QaEvidencePanel } from "../src/components/harness-progress";

const TS = "2026-11-25T04:30:00.000Z";
const SHA40 = "a".repeat(40);
const SHA64 = "b".repeat(64);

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

describe("QaEvidencePanel", () => {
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
