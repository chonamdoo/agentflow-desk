import { describe, expect, it } from "vitest";
import {
  ApproveQaRequestBody,
  CreateQaRequestBody,
  computeQaOverallVerdict,
  EventEnvelope,
  MobileScope,
  QA_NODE_SCOPE,
  QaArtifact,
  QaAttempt,
  QaJobCause,
  QaJobResult,
  QaJobState,
  QaNodeClaimRequest,
  QaNodeClaimResponse,
  QaNodeHeartbeatResponse,
  QaNodeLeaseRequest,
  QaNodeListResponse,
  QaNodeReportRequest,
  QaPlatform,
  QaRequest,
  QaRequestListResponse,
  QaRequestState,
  QaResultEvent,
  QaVerdict,
  TailscalePairRequest,
} from "../src";

const SHA256_A = "a".repeat(64);
const SHA256_B = "b".repeat(64);
const SHA256_C = "c".repeat(64);
const COMMIT_SHA = "4f9bf4e51234567890abcdef1234567890abcdef";
const TS = "2026-11-26T12:00:00.000Z";

const roundTrip = <T>(schema: { parse: (v: unknown) => T }, value: T) =>
  expect(schema.parse(JSON.parse(JSON.stringify(value)))).toEqual(value);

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
  it("validates QaPlatform, QaRequestState, QaJobState, QaJobCause, and QaVerdict enums", () => {
    expect(QaPlatform.options).toEqual(["android", "ios"]);
    expect(QaRequestState.options).toEqual(["draft", "approved", "closed"]);
    expect(QaJobState.options).toEqual([
      "queued",
      "leased",
      "running",
      "reported",
      "unknown",
      "cancelled",
    ]);
    expect(QaJobCause.options).toEqual(["initial", "human_rerun"]);
    expect(QaVerdict.options).toEqual(["PASS", "FAIL", "BLOCKED", "unknown"]);

    expect(QaPlatform.safeParse("web").success).toBe(false);
    expect(QaRequestState.safeParse("running").success).toBe(false);
    expect(QaJobState.safeParse("done").success).toBe(false);
    expect(QaVerdict.safeParse("SKIPPED").success).toBe(false);
  });

  it("requires qa:node to be an accepted MobileScope for QA node pairing", () => {
    expect(QA_NODE_SCOPE).toBe("qa:node");
    expect(MobileScope.parse("qa:node")).toBe("qa:node");
    expect(TailscalePairRequest.parse({ scope: "qa:node" }).scope).toBe("qa:node");
  });

  it("round-trips QaArtifact, QaJobResult, QaAttempt, QaRequest, and QaResultEvent", () => {
    roundTrip(QaArtifact, sampleArtifact);
    roundTrip(QaJobResult, sampleResult);
    roundTrip(QaAttempt, sampleAttempt);
    roundTrip(QaRequest, sampleRequest);
    roundTrip(QaRequestListResponse, { requests: [sampleRequest] });
    roundTrip(QaResultEvent, sampleResultEvent);
  });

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

  it("validates QA API and QA node wire request/response schemas", () => {
    roundTrip(CreateQaRequestBody, {
      requestId: "req-2",
      projectId: "proj-1",
      afRun: "run-0196a",
      suiteId: "smoke-p0",
      requiredPlatforms: ["android", "ios"],
    });
    expect(
      CreateQaRequestBody.safeParse({
        requestId: "req-2",
        projectId: "proj-1",
        afRun: "run-0196a",
        suiteId: "smoke-p0",
        requiredPlatforms: [],
      }).success,
    ).toBe(false);

    roundTrip(ApproveQaRequestBody, { expectedPayloadSha256: SHA256_C });
    expect(ApproveQaRequestBody.safeParse({ expectedPayloadSha256: "short" }).success).toBe(false);

    roundTrip(QaNodeClaimRequest, { platforms: ["android"], projectIds: ["proj-1"] });
    roundTrip(QaNodeClaimResponse, {
      job: {
        requestId: "req-1",
        platform: "android",
        attempt: 1,
        leaseId: "lease-1",
        projectId: "proj-1",
        afRun: "run-0196a",
        commitSha: COMMIT_SHA,
        suiteId: "smoke-p0",
        suiteVersion: "sha256:v1",
      },
    });
    roundTrip(QaNodeClaimResponse, { job: null });
    roundTrip(QaNodeLeaseRequest, { leaseId: "lease-1" });
    roundTrip(QaNodeHeartbeatResponse, {
      ok: true,
      cancelRequested: false,
      leaseExpiresInMs: 30_000,
    });
    roundTrip(QaNodeReportRequest, {
      leaseId: "lease-1",
      status: "BLOCKED",
      code: "binding_mismatch",
      builtCommitSha: COMMIT_SHA,
      artifactSha256: SHA256_A,
      installedSha256: SHA256_B,
      appQaRunId: "dq-req-1-android-1",
      deviceId: "emulator-5554",
      deviceName: "Pixel_8_API_35",
      osVersion: "Android 15",
      requiredTestIds: ["smoke.launch"],
      tests: [],
      failedStep: null,
      resultSha256: SHA256_C,
      artifactIds: ["art-summary-json"],
    });
  });

  it("keeps QaRequest.nodeOnline optional with no default and boolean-only", () => {
    expect(QaRequest.parse({ ...sampleRequest, nodeOnline: true }).nodeOnline).toBe(true);
    expect(QaRequest.parse({ ...sampleRequest, nodeOnline: false }).nodeOnline).toBe(false);

    const absent = QaRequest.parse(sampleRequest);
    expect(absent.nodeOnline).toBeUndefined();
    expect("nodeOnline" in absent).toBe(false);

    expect(QaRequest.safeParse({ ...sampleRequest, nodeOnline: "true" }).success).toBe(false);
    expect(QaRequest.safeParse({ ...sampleRequest, nodeOnline: null }).success).toBe(false);
    expect(QaRequest.safeParse({ ...sampleRequest, nodeOnline: 1 }).success).toBe(false);
  });

  it("validates QaNodeListResponse nodes and strips unknown fields", () => {
    const node: QaNodeListResponse["nodes"][number] = {
      nodeId: "node-1",
      label: "Mac mini QA",
      platforms: ["android", "ios"],
      projectIds: ["proj-1", "p".repeat(201)],
      online: true,
    };
    const wildcard: QaNodeListResponse["nodes"][number] = {
      nodeId: "n".repeat(201),
      label: "L".repeat(201),
      platforms: [],
      projectIds: [],
      online: false,
    };

    roundTrip(QaNodeListResponse, { nodes: [node, wildcard], anyOnline: true });
    roundTrip(QaNodeListResponse, { nodes: [], anyOnline: false });

    const connected = { ...node, sessionId: "session-1", state: "active", lastSeenAt: TS };
    roundTrip(QaNodeListResponse, { nodes: [connected], anyOnline: true });
    roundTrip(QaNodeListResponse, { nodes: [{ ...connected, lastSeenAt: null }], anyOnline: true });

    const stripped = QaNodeListResponse.parse({
      nodes: [{ ...connected, sessionToken: "secret", deviceName: "ignored" }],
      anyOnline: true,
      extra: "ignored",
    });
    expect(stripped).toEqual({ nodes: [connected], anyOnline: true });

    const { platforms: _p, ...missingPlatforms } = node;
    const { projectIds: _i, ...missingProjectIds } = node;
    const { online: _o, ...missingOnline } = node;
    const { nodeId: _n, ...missingNodeId } = node;
    const { label: _l, ...missingLabel } = node;
    const invalidNodes: unknown[] = [
      missingPlatforms,
      missingProjectIds,
      missingOnline,
      missingNodeId,
      missingLabel,
      { ...node, nodeId: "" },
      { ...node, label: "" },
      { ...node, platforms: ["web"] },
      { ...node, platforms: "android" },
      { ...node, projectIds: [""] },
      { ...node, projectIds: null },
      { ...node, online: "true" },
      { ...node, online: null },
    ];
    for (const invalid of invalidNodes) {
      expect(QaNodeListResponse.safeParse({ nodes: [invalid], anyOnline: true }).success).toBe(
        false,
      );
    }

    expect(QaNodeListResponse.safeParse({ nodes: [node] }).success).toBe(false);
    expect(QaNodeListResponse.safeParse({ nodes: [node], anyOnline: "yes" }).success).toBe(false);
    expect(QaNodeListResponse.safeParse({ anyOnline: true }).success).toBe(false);
    expect(QaNodeListResponse.safeParse({ nodes: node, anyOnline: true }).success).toBe(false);
  });

  it("parses qa.result through EventEnvelope", () => {
    const parsed = EventEnvelope.parse({
      seq: 42,
      sessionId: null,
      ts: TS,
      type: "qa.result",
      payload: sampleResultEvent,
    });
    expect(parsed.type).toBe("qa.result");
    if (parsed.type === "qa.result") {
      expect(parsed.payload.isAfRunDone).toBe(false);
      expect(parsed.payload.status).toBe("FAIL");
    }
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
