import { describe, expect, it } from "vitest";
import {
  computeQaOverallVerdict,
  type QaArtifact,
  QaAttempt,
  QaJobResult,
  type QaJobState,
  type QaPlatform,
  QaRequest,
  QaResultEvent,
  type QaVerdict,
} from "../src";

const SHA256_A = "a".repeat(64);
const SHA256_B = "b".repeat(64);
const SHA256_C = "c".repeat(64);
const COMMIT_SHA = "4f9bf4e51234567890abcdef1234567890abcdef";
const TS = "2026-11-26T12:00:00.000Z";

const sampleArtifact: QaArtifact = {
  artifactId: "art-summary-json",
  kind: "summary_json",
  relPath: "requests/req-1/android/1/summary.json",
  sha256: SHA256_A,
  bytes: 2048,
};

const sampleResult: QaJobResult = {
  status: "PASS",
  code: null,
  builtCommitSha: COMMIT_SHA,
  artifactSha256: SHA256_A,
  installedSha256: SHA256_A,
  appQaRunId: "dq-req-1-android-1",
  deviceId: "emulator-5554",
  deviceName: "Pixel_8_API_35",
  osVersion: "Android 15",
  requiredTestIds: ["smoke.launch", "smoke.home_text"],
  tests: [
    { id: "smoke.launch", status: "PASS", durationMs: 1200 },
    { id: "smoke.home_text", status: "PASS", durationMs: 850 },
  ],
  failedStep: null,
  resultSha256: SHA256_B,
  isAfRunDone: false,
};

const sampleAttempt: QaAttempt = {
  requestId: "req-1",
  platform: "android",
  attempt: 1,
  state: "reported",
  cause: "initial",
  cancelRequestedAt: null,
  result: sampleResult,
  artifacts: [sampleArtifact],
  isAfRunDone: false,
};

const sampleRequest: QaRequest = {
  requestId: "req-1",
  projectId: "proj-1",
  afRun: "run-0196a",
  cardKey: "card:c-1",
  afRequestId: "af-req-1",
  commitSha: COMMIT_SHA,
  suiteId: "smoke-p0",
  suiteVersion: "sha256:v1",
  requiredPlatforms: ["android", "ios"],
  payloadSha256: SHA256_C,
  state: "approved",
  approvedBy: "desktop_owner",
  approvedAt: TS,
  attempts: [sampleAttempt],
  isAfRunDone: false,
};

const sampleResultEvent: QaResultEvent = {
  requestId: "req-1",
  projectId: "proj-1",
  afRun: "run-0196a",
  cardKey: "card:c-1",
  platform: "android",
  attempt: 1,
  status: "FAIL",
  code: null,
  failedStep: "smoke.home_text",
  evidencePath: "requests/req-1/android/1/report.html",
  isAfRunDone: false,
};

describe("QA contracts", () => {
  it("enforces isAfRunDone: false on all QA result, attempt, request, and event schemas", () => {
    expect(QaJobResult.safeParse({ ...sampleResult, isAfRunDone: true }).success).toBe(false);
    expect(QaAttempt.safeParse({ ...sampleAttempt, isAfRunDone: true }).success).toBe(false);
    expect(QaRequest.safeParse({ ...sampleRequest, isAfRunDone: true }).success).toBe(false);
    expect(QaResultEvent.safeParse({ ...sampleResultEvent, isAfRunDone: true }).success).toBe(
      false,
    );

    const { isAfRunDone: _r, ...resultWithoutFlag } = sampleResult;
    const { isAfRunDone: _a, ...attemptWithoutFlag } = sampleAttempt;
    const { isAfRunDone: _q, ...requestWithoutFlag } = sampleRequest;
    const { isAfRunDone: _e, ...eventWithoutFlag } = sampleResultEvent;

    expect(QaJobResult.safeParse(resultWithoutFlag).success).toBe(false);
    expect(QaAttempt.safeParse(attemptWithoutFlag).success).toBe(false);
    expect(QaRequest.safeParse(requestWithoutFlag).success).toBe(false);
    expect(QaResultEvent.safeParse(eventWithoutFlag).success).toBe(false);
  });

  it("computes overall QA verdict following PASS-all else FAIL > BLOCKED > unknown > queued", () => {
    const makeAttempt = (
      platform: QaPlatform,
      attempt: number,
      state: QaJobState,
      status?: QaVerdict,
    ): QaAttempt => ({
      ...sampleAttempt,
      platform,
      attempt,
      state,
      result: status ? { ...sampleResult, status } : null,
    });

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [makeAttempt("android", 1, "reported", "PASS"), makeAttempt("ios", 1, "reported", "PASS")],
      ),
    ).toBe("PASS");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [makeAttempt("android", 1, "reported", "PASS"), makeAttempt("ios", 1, "queued")],
      ),
    ).toBe("queued");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [
          makeAttempt("android", 1, "reported", "FAIL"),
          makeAttempt("ios", 1, "reported", "BLOCKED"),
        ],
      ),
    ).toBe("FAIL");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [makeAttempt("android", 1, "reported", "BLOCKED"), makeAttempt("ios", 1, "unknown")],
      ),
    ).toBe("BLOCKED");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [makeAttempt("android", 1, "reported", "PASS"), makeAttempt("ios", 1, "unknown")],
      ),
    ).toBe("unknown");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [
          makeAttempt("android", 1, "reported", "FAIL"),
          makeAttempt("android", 2, "reported", "PASS"),
          makeAttempt("ios", 1, "reported", "PASS"),
        ],
      ),
    ).toBe("PASS");
  });
});
