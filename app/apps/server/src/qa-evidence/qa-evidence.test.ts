import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { QaEvidenceSubmitRequest } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { QaEvidenceCollector } from "./store";
import { hashDeviceSerial, verifyQaArtifactsOnDisk } from "./verifier";

const VALID_SHA = "c".repeat(40);
const OTHER_SHA = "d".repeat(40);
const VALID_ARTIFACT_SHA = "e".repeat(64);
const TS = "2026-11-25T04:30:00.000Z";

function makeBaseAndroidRequest(
  overrides: Partial<QaEvidenceSubmitRequest> = {},
): QaEvidenceSubmitRequest {
  const serialHash = hashDeviceSerial("emulator-5554");
  return {
    projectId: "proj-game",
    runId: "run-1",
    layer: "android_qa_observation",
    hostCli: "codex",
    externalManualHandoff: true,
    build: {
      platform: "android",
      packageName: "com.example.lowpoly",
      sourceCommitSha: VALID_SHA,
      artifactSha256: VALID_ARTIFACT_SHA,
      versionCode: 101,
      versionName: "1.0.1",
      buildVariant: "internal_test",
      producer: "play-internal-track",
    },
    device: {
      deviceAlias: "pixel-lab-01",
      deviceSerialHash: serialHash,
      dedicatedTestDevice: true,
      dedicatedTestAccount: true,
      notificationsDisabled: true,
      preCaptureConsentRecorded: true,
      screenWidthPx: 1080,
      screenHeightPx: 2400,
      resetAfterRunStatus: "pending_human_reset",
    },
    triage: {
      playTrack: "internal",
      playReleaseStatus: "completed",
      playVersionCodes: [101],
      sentryRelease: "com.example.lowpoly@1.0.1+101",
      sentryOverriddenName: false,
      accessStatus: "matched",
    },
    transitions: [
      {
        stepId: "launch-game",
        actionSent: true,
        conditionPreexistingTrue: false,
        verificationMatched: true,
        observedBehaviorConfirmed: true,
        uiNodesAvailable: true,
        baselinePresent: true,
        baselineSerialHash: serialHash,
        candidateSerialHash: serialHash,
        baselineViewport: "1080x2400",
        candidateViewport: "1080x2400",
        note: "Start button launched match screen",
      },
    ],
    staticPreflight: null,
    manualVerification: null,
    storeDecision: null,
    artifacts: [],
    unverifiedScopeNote: "Only start flow observed",
    ...overrides,
  };
}

describe("QaEvidenceCollector & verifier", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("hashes raw device serial, strips raw serial from record, and enforces non-approval invariants", () => {
    const collector = new QaEvidenceCollector();
    const req = makeBaseAndroidRequest({
      device: {
        deviceAlias: "pixel-lab-01",
        deviceSerialHash: null,
        dedicatedTestDevice: true,
        dedicatedTestAccount: true,
        notificationsDisabled: true,
        preCaptureConsentRecorded: true,
        screenWidthPx: 1080,
        screenHeightPx: 2400,
        resetAfterRunStatus: "pending_human_reset",
      },
      rawDeviceSerial: "R5CT1234567",
    });

    const record = collector.submit(req, "desktop_owner:local-human", TS);
    expect(record.verdict.status).toBe("observed_valid");
    expect(record.verdict.isAfRunDone).toBe(false);
    expect(record.verdict.isStoreApproval).toBe(false);
    expect(record.verdict.isM6ObserveGate).toBe(false);
    expect(record.device?.deviceSerialHash).toBe(hashDeviceSerial("R5CT1234567"));
    expect(JSON.stringify(record)).not.toContain("R5CT1234567");
  });

  it("AT7: rejects personal device, missing consent, missing baseline, serial/viewport mismatch, preexisting true condition, and canvas without UI nodes", () => {
    const collector = new QaEvidenceCollector();
    const baseReq = makeBaseAndroidRequest();
    const baseDevice = baseReq.device;
    const baseStep = baseReq.transitions[0];
    if (!baseDevice || !baseStep) {
      throw new Error("Expected base device and step in test fixture");
    }

    const personalDevice = collector.submit(
      makeBaseAndroidRequest({
        device: { ...baseDevice, dedicatedTestDevice: false },
      }),
      "desktop_owner:local-human",
      TS,
    );
    expect(personalDevice.verdict.status).toBe("device_policy_rejected");

    const noConsent = collector.submit(
      makeBaseAndroidRequest({
        device: { ...baseDevice, preCaptureConsentRecorded: false },
      }),
      "desktop_owner:local-human",
      TS,
    );
    expect(noConsent.verdict.status).toBe("device_policy_rejected");

    const missingBaseline = collector.submit(
      makeBaseAndroidRequest({
        transitions: [
          {
            ...baseStep,
            baselinePresent: false,
          },
        ],
      }),
      "desktop_owner:local-human",
      TS,
    );
    expect(missingBaseline.verdict.status).toBe("not_comparable");

    const viewportMismatch = collector.submit(
      makeBaseAndroidRequest({
        transitions: [
          {
            ...baseStep,
            candidateViewport: "1440x3120",
          },
        ],
      }),
      "desktop_owner:local-human",
      TS,
    );
    expect(viewportMismatch.verdict.status).toBe("not_comparable");

    const preexistingTrue = collector.submit(
      makeBaseAndroidRequest({
        transitions: [
          {
            ...baseStep,
            conditionPreexistingTrue: true,
          },
        ],
      }),
      "desktop_owner:local-human",
      TS,
    );
    expect(preexistingTrue.verdict.status).toBe("transition_unconfirmed");

    const gameCanvas = collector.submit(
      makeBaseAndroidRequest({
        transitions: [
          {
            ...baseStep,
            uiNodesAvailable: false,
          },
        ],
      }),
      "desktop_owner:local-human",
      TS,
    );
    expect(gameCanvas.verdict.status).toBe("human_play_required");
  });

  it("AT8: separates static preflight blocking and incomplete coverage, rejects web-only for Android, flags superseded manual checks, and marks unverified store decisions", () => {
    const collector = new QaEvidenceCollector();

    const webOnly = collector.submit(
      {
        ...makeBaseAndroidRequest(),
        layer: "static_preflight",
        device: null,
        transitions: [],
        triage: null,
        staticPreflight: {
          toolName: "app-store-compliance-guard",
          toolVersion: "45248a7",
          invocationMode: "standalone_guard",
          appDirId: "mobile",
          expectedPlatform: "android",
          actualPlatform: "web_only",
          exitCode: 0,
          blockingCount: 0,
          highSeverityRemaining: 0,
          uncheckedCount: 0,
          exceptionCount: 0,
          coverageComplete: true,
          executedAt: TS,
          excludeFromModelMemoryAndRag: true,
        },
      },
      "desktop_owner:local-human",
      TS,
    );
    expect(webOnly.verdict.status).toBe("blocked_or_incomplete");

    const blockingAndIncomplete = collector.submit(
      {
        ...makeBaseAndroidRequest(),
        layer: "static_preflight",
        device: null,
        transitions: [],
        triage: null,
        staticPreflight: {
          toolName: "app-store-compliance-guard",
          toolVersion: "45248a7",
          invocationMode: "standalone_guard",
          appDirId: "mobile",
          expectedPlatform: "android",
          actualPlatform: "android",
          exitCode: 2,
          blockingCount: 1,
          highSeverityRemaining: 1,
          uncheckedCount: 3,
          exceptionCount: 0,
          coverageComplete: false,
          executedAt: TS,
          excludeFromModelMemoryAndRag: true,
        },
      },
      "desktop_owner:local-human",
      TS,
    );
    expect(blockingAndIncomplete.verdict.status).toBe("blocked_or_incomplete");
    expect(blockingAndIncomplete.verdict.blockingAndIncompleteCoexist).toBe(true);

    const hookZero = collector.submit(
      {
        ...makeBaseAndroidRequest(),
        layer: "static_preflight",
        device: null,
        transitions: [],
        triage: null,
        staticPreflight: {
          toolName: "app-store-compliance-guard",
          toolVersion: "45248a7",
          invocationMode: "hook",
          appDirId: "mobile",
          expectedPlatform: "android",
          actualPlatform: "android",
          exitCode: 0,
          blockingCount: 0,
          highSeverityRemaining: 0,
          uncheckedCount: 0,
          exceptionCount: 0,
          coverageComplete: true,
          executedAt: TS,
          excludeFromModelMemoryAndRag: true,
        },
      },
      "desktop_owner:local-human",
      TS,
    );
    expect(hookZero.verdict.status).toBe("unverified_source");

    const manualWebDeletion = collector.submit(
      {
        ...makeBaseAndroidRequest(),
        layer: "manual_verification",
        device: null,
        transitions: [],
        triage: null,
        manualVerification: {
          checkKind: "play_external_web_deletion",
          checkedAt: TS,
          targetBuildSha: VALID_SHA,
          targetBuildArtifactSha256: VALID_ARTIFACT_SHA,
          declarationVersion: "v1",
          deviceAlias: null,
          webUrl: "https://example.com/delete-account",
          verifiedByHuman: true,
          summary: "Verified external web deletion flow",
        },
      },
      "desktop_owner:local-human",
      TS,
    );
    expect(manualWebDeletion.verdict.status).toBe("observed_valid");

    const listOnNewBuild = collector.list({
      projectId: "proj-game",
      layer: "manual_verification",
      currentBuildSha: OTHER_SHA,
    });
    expect(listOnNewBuild.records[0]?.verdict.status).toBe("superseded_previous_build");

    const unverifiedStore = collector.submit(
      {
        ...makeBaseAndroidRequest(),
        layer: "store_decision",
        device: null,
        transitions: [],
        triage: null,
        storeDecision: {
          store: "google_play",
          track: "production",
          decision: "approved",
          officialNoticeRef: null,
          noticeDate: null,
          attribution: "official_notice_verified",
        },
      },
      "desktop_owner:local-human",
      TS,
    );
    expect(unverifiedStore.storeDecision?.attribution).toBe("user_reported_unverified");
    expect(unverifiedStore.verdict.status).toBe("user_reported_unverified");
  });

  it("rejects plaintext demo passwords and verifies artifacts on disk with symlink confinement", () => {
    const rootDir = mkdtempSync(join(tmpdir(), "qa-ev-root-"));
    const outsideDir = mkdtempSync(join(tmpdir(), "qa-ev-out-"));
    tempDirs.push(rootDir, outsideDir);

    mkdirSync(join(rootDir, "captures"), { recursive: true });
    const pngBytes = Buffer.from("fake-png-strip-bytes", "utf8");
    const pngSha = createHash("sha256").update(pngBytes).digest("hex");
    writeFileSync(join(rootDir, "captures", "strip.png"), pngBytes);

    const outsideFile = join(outsideDir, "leak.txt");
    writeFileSync(outsideFile, "outside");
    symlinkSync(outsideFile, join(rootDir, "captures", "escape.txt"));

    const validCheck = verifyQaArtifactsOnDisk(
      [
        {
          artifactId: "a1",
          kind: "moru_record_frames_png_strip",
          relativePath: "captures/strip.png",
          mimeType: "image/png",
          sha256: pngSha,
          sizeBytes: pngBytes.length,
          capturedAt: TS,
          humanExportApproved: false,
          frameCount: 8,
          durationSec: 4,
          fps: 2,
        },
      ],
      rootDir,
    );
    expect(validCheck.ok).toBe(true);

    const escapeCheck = verifyQaArtifactsOnDisk(
      [
        {
          artifactId: "a2",
          kind: "manual_checklist_note",
          relativePath: "captures/escape.txt",
          mimeType: "text/plain",
          sha256: createHash("sha256").update("outside").digest("hex"),
          sizeBytes: 7,
          capturedAt: TS,
          humanExportApproved: false,
        },
      ],
      rootDir,
    );
    expect(escapeCheck.ok).toBe(false);
    expect(escapeCheck.errors[0]).toContain("escapes artifact root");

    const collector = new QaEvidenceCollector({ artifactRootDir: rootDir });
    expect(() =>
      collector.submit(
        makeBaseAndroidRequest({
          unverifiedScopeNote: "demo password: SuperSecretPassword123!",
        }),
        "desktop_owner:local-human",
        TS,
      ),
    ).toThrow(/password/i);
  });
});
