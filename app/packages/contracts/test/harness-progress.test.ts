import {
  HARNESS_PROGRESS_SCHEMA_VERSION,
  HarnessRunProgressSnapshot,
  QA_EVIDENCE_SCHEMA_VERSION,
  QaArtifactRef,
  QaEvidenceListResponse,
  QaEvidenceRecord,
  QaEvidenceSubmitRequest,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import sharedQaFixture from "./fixtures/qa-evidence-strict-samples.json";

const VALID_SHA256 = "a".repeat(64);
const VALID_GIT_SHA = "b".repeat(40);
const VALID_TS = "2026-11-25T04:30:00.000Z";

describe("harness-progress contracts", () => {
  it("validates a strict read-only HarnessRunProgressSnapshot", () => {
    const parsed = HarnessRunProgressSnapshot.parse({
      schema: HARNESS_PROGRESS_SCHEMA_VERSION,
      runId: "run-01",
      projectId: "proj-1",
      cardKey: "card:demo",
      provider: "codex",
      adapter: "codex_app_server",
      providerVersion: "0.171.0",
      providerSessionId: "sess-1",
      epoch: 1,
      connected: true,
      supportState: "supported",
      readOnly: true,
      managedRun: {
        runId: "run-01",
        projectId: "proj-1",
        cardKey: "card:demo",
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
        completedCount: 1,
        totalCount: 2,
        phases: [
          {
            phaseId: "turn:turn-1",
            title: "Codex Plan",
            completedCount: 1,
            totalCount: 2,
            active: true,
            items: [
              { itemId: null, label: "Step one", status: "completed" },
              { itemId: null, label: "Step two", status: "in_progress" },
            ],
          },
        ],
        lastObservedAt: VALID_TS,
      },
      children: {
        supportState: "supported",
        authoritativeEmpty: false,
        runningCount: 1,
        unconfirmedCount: 0,
        previousConnectionCount: 0,
        entries: [
          {
            key: "card:demo|codex_app_server|sess-1|child-1",
            childId: "child-1",
            shortIdTag: "child-1",
            displayName: "Worker A",
            role: "reviewer",
            status: "running",
            observedRunning: true,
            identityScope: "session_stable",
            epoch: 1,
            firstObservedSeq: 0,
            firstObservedAt: VALID_TS,
            lastObservedAt: VALID_TS,
            providerVersion: "0.171.0",
            parentId: null,
            depth: 1,
            spawnRequestOnly: false,
          },
        ],
        lastObservedAt: VALID_TS,
      },
      compositeModel: null,
      lastObservedAt: VALID_TS,
      droppedSensitiveFieldCount: 0,
    });

    expect(parsed.readOnly).toBe(true);
    expect(parsed.managedRun.runDoneVerified).toBe(false);
  });

  it("rejects writable or unknown fields in HarnessRunProgressSnapshot", () => {
    const bad = HarnessRunProgressSnapshot.safeParse({
      schema: HARNESS_PROGRESS_SCHEMA_VERSION,
      runId: "run-01",
      projectId: "proj-1",
      cardKey: "card:demo",
      provider: "codex",
      adapter: "codex_app_server",
      providerVersion: null,
      providerSessionId: null,
      epoch: 1,
      connected: true,
      supportState: "not_yet_received",
      readOnly: false,
      managedRun: {
        runId: "run-01",
        projectId: "proj-1",
        cardKey: "card:demo",
        cardState: "WORKING",
        desired: "live",
        runDoneVerified: false,
        capacityCounted: 1,
        attempt: null,
      },
      plan: {
        supportState: "not_yet_received",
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
        supportState: "not_yet_received",
        authoritativeEmpty: false,
        runningCount: null,
        unconfirmedCount: 0,
        previousConnectionCount: 0,
        entries: [],
        lastObservedAt: null,
      },
      compositeModel: null,
      lastObservedAt: null,
      droppedSensitiveFieldCount: 0,
    });
    expect(bad.success).toBe(false);
  });

  it("enforces Moru PNG frame strip constraints and safe relative paths on QaArtifactRef", () => {
    const valid = QaArtifactRef.safeParse({
      artifactId: "art-1",
      kind: "moru_record_frames_png_strip",
      relativePath: "android-qa/frames-01.png",
      mimeType: "image/png",
      sha256: VALID_SHA256,
      sizeBytes: 1024,
      capturedAt: VALID_TS,
      humanExportApproved: false,
      frameCount: 16,
      durationSec: 8,
      fps: 2,
    });
    expect(valid.success).toBe(true);

    const tooManyFrames = QaArtifactRef.safeParse({
      artifactId: "art-2",
      kind: "moru_record_frames_png_strip",
      relativePath: "android-qa/frames-02.png",
      mimeType: "image/png",
      sha256: VALID_SHA256,
      sizeBytes: 1024,
      capturedAt: VALID_TS,
      humanExportApproved: false,
      frameCount: 17,
    });
    expect(tooManyFrames.success).toBe(false);

    const wrongMime = QaArtifactRef.safeParse({
      artifactId: "art-3",
      kind: "moru_record_frames_png_strip",
      relativePath: "android-qa/clip.mp4",
      mimeType: "image/jpeg",
      sha256: VALID_SHA256,
      sizeBytes: 1024,
      capturedAt: VALID_TS,
      humanExportApproved: false,
    });
    expect(wrongMime.success).toBe(false);

    const ledgerPath = QaArtifactRef.safeParse({
      artifactId: "art-4",
      kind: "manual_checklist_note",
      relativePath: ".agent-flow/runs/r1/note.txt",
      mimeType: "text/plain",
      sha256: VALID_SHA256,
      sizeBytes: 64,
      capturedAt: VALID_TS,
      humanExportApproved: false,
    });
    expect(ledgerPath.success).toBe(false);

    const traversalPath = QaArtifactRef.safeParse({
      artifactId: "art-5",
      kind: "manual_checklist_note",
      relativePath: "../escape/note.txt",
      mimeType: "text/plain",
      sha256: VALID_SHA256,
      sizeBytes: 64,
      capturedAt: VALID_TS,
      humanExportApproved: false,
    });
    expect(traversalPath.success).toBe(false);
  });

  it("enforces ORA memory exclusion and non-approval invariants in QA evidence schemas", () => {
    const req = QaEvidenceSubmitRequest.safeParse({
      projectId: "proj-mobile",
      layer: "static_preflight",
      hostCli: "manual_external",
      build: {
        platform: "android",
        packageName: "com.example.lowpoly",
        sourceCommitSha: VALID_GIT_SHA,
        artifactSha256: VALID_SHA256,
        versionCode: 42,
        versionName: "1.2.0",
        buildVariant: "release",
        producer: "ci-release-signer",
      },
      staticPreflight: {
        toolName: "app-store-compliance-guard",
        toolVersion: "45248a7",
        invocationMode: "standalone_guard",
        appDirId: "android-app",
        expectedPlatform: "android",
        actualPlatform: "android",
        exitCode: 0,
        blockingCount: 0,
        highSeverityRemaining: 0,
        uncheckedCount: 0,
        exceptionCount: 0,
        coverageComplete: true,
        executedAt: VALID_TS,
        excludeFromModelMemoryAndRag: false,
      },
    });
    expect(req.success).toBe(false);

    const forgedApproval = QaEvidenceRecord.safeParse({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      evidenceId: "qa-1",
      projectId: "proj-mobile",
      runId: null,
      layer: "store_decision",
      hostCli: "manual_external",
      externalManualHandoff: true,
      submittedBy: "desktop_owner:local-human",
      submittedAt: VALID_TS,
      build: {
        platform: "android",
        packageName: "com.example.lowpoly",
        sourceCommitSha: VALID_GIT_SHA,
        artifactSha256: VALID_SHA256,
        versionCode: 42,
        versionName: "1.2.0",
        buildVariant: "release",
        producer: "ci-release-signer",
      },
      device: null,
      triage: null,
      transitions: [],
      staticPreflight: null,
      manualVerification: null,
      storeDecision: {
        store: "google_play",
        track: "internal",
        decision: "approved",
        officialNoticeRef: "notice-1",
        noticeDate: VALID_TS,
        attribution: "official_notice_verified",
      },
      artifacts: [],
      unverifiedScopeNote: null,
      verdict: {
        status: "observed_valid",
        reasons: ["ok"],
        blockingAndIncompleteCoexist: false,
        isStoreApproval: true,
        isAfRunDone: false,
        isM6ObserveGate: false,
      },
    });
    expect(forgedApproval.success).toBe(false);
  });

  it("validates shared QA evidence strict samples fixture against zod schemas", () => {
    const layers = [
      "release_build",
      "android_qa_observation",
      "static_preflight",
      "manual_verification",
      "store_decision",
    ] as const;

    const validRecords = [];
    for (const layer of layers) {
      const submit = QaEvidenceSubmitRequest.safeParse(sharedQaFixture.validSubmitSamples[layer]);
      expect(submit.success, `validSubmitSamples.${layer}`).toBe(true);

      const record = QaEvidenceRecord.safeParse(sharedQaFixture.validRecordSamples[layer]);
      expect(record.success, `validRecordSamples.${layer}`).toBe(true);
      if (record.success) {
        validRecords.push(record.data);
      }
    }

    const listResp = QaEvidenceListResponse.safeParse({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T04:31:00.000Z",
      records: validRecords,
      countsByLayer: {
        release_build: 1,
        android_qa_observation: 1,
        static_preflight: 1,
        manual_verification: 1,
        store_decision: 1,
      },
    });
    expect(listResp.success).toBe(true);

    for (const bad of sharedQaFixture.invalidSubmitCases) {
      const parsed = QaEvidenceSubmitRequest.safeParse(bad.payload);
      expect(parsed.success, `invalidSubmitCases.${bad.name}`).toBe(false);
    }

    for (const nonPassing of sharedQaFixture.nonPassingValidSubmitCases) {
      const parsed = QaEvidenceSubmitRequest.safeParse(nonPassing.payload);
      expect(parsed.success, `nonPassingValidSubmitCases.${nonPassing.name}`).toBe(true);
    }
  });
});
