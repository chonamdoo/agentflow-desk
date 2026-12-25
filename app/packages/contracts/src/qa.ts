import { z } from "zod";
import { Id, Timestamp } from "./common";

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const GIT_COMMIT_SHA_RE = /^[0-9a-f]{7,40}$/i;

export const QA_NODE_SCOPE = "qa:node" as const;

export const QaPlatform = z.enum(["android", "ios"]);
export type QaPlatform = z.infer<typeof QaPlatform>;

export const QaRequestState = z.enum(["draft", "approved", "closed"]);
export type QaRequestState = z.infer<typeof QaRequestState>;

export const QaJobState = z.enum([
  "queued",
  "leased",
  "running",
  "reported",
  "unknown",
  "cancelled",
]);
export type QaJobState = z.infer<typeof QaJobState>;

export const QaJobCause = z.enum(["initial", "human_rerun"]);
export type QaJobCause = z.infer<typeof QaJobCause>;

export const QaVerdict = z.enum(["PASS", "FAIL", "BLOCKED", "unknown"]);
export type QaVerdict = z.infer<typeof QaVerdict>;

export const QaArtifact = z.object({
  artifactId: Id,
  kind: z.string().min(1).max(64),
  relPath: z.string().min(1).max(512),
  sha256: z.string().regex(SHA256_HEX_RE),
  bytes: z.int().nonnegative(),
});
export type QaArtifact = z.infer<typeof QaArtifact>;

export const QaTestResult = z.object({
  id: z.string().min(1).max(200),
  status: QaVerdict,
  message: z.string().max(2000).optional(),
  durationMs: z.int().nonnegative().optional(),
});
export type QaTestResult = z.infer<typeof QaTestResult>;

/** Recorded build-bound QA job outcome; never counts as `af` `run.done`. */
export const QaJobResult = z.object({
  status: QaVerdict,
  code: z.string().min(1).max(128).nullable().optional(),
  builtCommitSha: z.string().regex(GIT_COMMIT_SHA_RE),
  artifactSha256: z.string().regex(SHA256_HEX_RE).nullable().optional(),
  installedSha256: z.string().regex(SHA256_HEX_RE).nullable().optional(),
  appQaRunId: z.string().min(1).max(200).nullable().optional(),
  deviceId: z.string().min(1).max(200).nullable().optional(),
  deviceName: z.string().min(1).max(200).nullable().optional(),
  osVersion: z.string().min(1).max(128).nullable().optional(),
  requiredTestIds: z.array(z.string().min(1).max(200)),
  tests: z.array(QaTestResult),
  failedStep: z.string().min(1).max(512).nullable().optional(),
  resultSha256: z.string().regex(SHA256_HEX_RE),
  isAfRunDone: z.literal(false),
});
export type QaJobResult = z.infer<typeof QaJobResult>;

/** Single platform execution attempt within a QA request. */
export const QaAttempt = z.object({
  requestId: Id,
  platform: QaPlatform,
  attempt: z.int().positive(),
  state: QaJobState,
  cause: QaJobCause,
  cancelRequestedAt: Timestamp.nullable(),
  result: QaJobResult.nullable().optional(),
  artifacts: z.array(QaArtifact).default([]),
  isAfRunDone: z.literal(false),
});
export type QaAttempt = z.infer<typeof QaAttempt>;

/** Persisted QA request tied to a core `afRun` and PR commit SHA. */
export const QaRequest = z.object({
  requestId: Id,
  projectId: Id,
  afRun: z.string().min(1).max(200),
  cardKey: z.string().min(1).max(200),
  afRequestId: Id.nullable(),
  commitSha: z.string().regex(GIT_COMMIT_SHA_RE),
  suiteId: z.string().min(1).max(128),
  suiteVersion: z.string().min(1).max(128),
  requiredPlatforms: z.array(QaPlatform).min(1),
  payloadSha256: z.string().regex(SHA256_HEX_RE),
  state: QaRequestState,
  approvedBy: z.string().min(1).max(128).nullable(),
  approvedAt: Timestamp.nullable(),
  attempts: z.array(QaAttempt).default([]),
  nodeOnline: z.boolean().optional(),
  isAfRunDone: z.literal(false),
});
export type QaRequest = z.infer<typeof QaRequest>;

/** Payload of the `qa.result` domain event emitted on `/ws` and push notifications. */
export const QaResultEvent = z.object({
  requestId: Id,
  projectId: Id,
  afRun: z.string().min(1).max(200),
  cardKey: z.string().min(1).max(200),
  platform: QaPlatform,
  attempt: z.int().positive(),
  status: QaVerdict,
  code: z.string().min(1).max(128).nullable().optional(),
  failedStep: z.string().min(1).max(512).nullable().optional(),
  evidencePath: z.string().min(1).max(512).nullable().optional(),
  isAfRunDone: z.literal(false),
});
export type QaResultEvent = z.infer<typeof QaResultEvent>;

export const CreateQaRequestBody = z.object({
  requestId: Id,
  projectId: Id,
  afRun: z.string().min(1).max(200),
  suiteId: z.string().min(1).max(128),
  requiredPlatforms: z.array(QaPlatform).min(1),
});
export type CreateQaRequestBody = z.infer<typeof CreateQaRequestBody>;

export const ApproveQaRequestBody = z.object({
  expectedPayloadSha256: z.string().regex(SHA256_HEX_RE),
});
export type ApproveQaRequestBody = z.infer<typeof ApproveQaRequestBody>;

export const QaRequestListResponse = z.object({
  requests: z.array(QaRequest),
});
export type QaRequestListResponse = z.infer<typeof QaRequestListResponse>;

export const QaNodeClaimRequest = z.object({
  platforms: z.array(QaPlatform).optional(),
  projectIds: z.array(Id).optional(),
});
export type QaNodeClaimRequest = z.infer<typeof QaNodeClaimRequest>;

export const QaNodeListResponse = z.object({
  nodes: z.array(
    z.object({
      nodeId: z.string().min(1),
      label: z.string().min(1),
      platforms: z.array(QaPlatform),
      projectIds: z.array(z.string().min(1)),
      online: z.boolean(),
      sessionId: z.string().optional(),
      state: z.string().optional(),
      lastSeenAt: z.string().nullable().optional(),
    }),
  ),
  anyOnline: z.boolean(),
});
export type QaNodeListResponse = z.infer<typeof QaNodeListResponse>;

export const QaNodeClaimedJob = z.object({
  requestId: Id,
  platform: QaPlatform,
  attempt: z.int().positive(),
  leaseId: Id,
  projectId: Id,
  afRun: z.string().min(1).max(200),
  commitSha: z.string().regex(GIT_COMMIT_SHA_RE),
  suiteId: z.string().min(1).max(128),
  suiteVersion: z.string().min(1).max(128),
});
export type QaNodeClaimedJob = z.infer<typeof QaNodeClaimedJob>;

export const QaNodeClaimResponse = z.object({
  job: QaNodeClaimedJob.nullable(),
});
export type QaNodeClaimResponse = z.infer<typeof QaNodeClaimResponse>;

export const QaNodeLeaseRequest = z.object({
  leaseId: Id,
});
export type QaNodeLeaseRequest = z.infer<typeof QaNodeLeaseRequest>;

export const QaNodeHeartbeatResponse = z.object({
  ok: z.literal(true),
  cancelRequested: z.boolean(),
  leaseExpiresInMs: z.int().nonnegative(),
});
export type QaNodeHeartbeatResponse = z.infer<typeof QaNodeHeartbeatResponse>;

export const QaNodeReportRequest = z.object({
  leaseId: Id,
  status: QaVerdict,
  code: z.string().min(1).max(128).nullable().optional(),
  builtCommitSha: z.string().regex(GIT_COMMIT_SHA_RE),
  artifactSha256: z.string().regex(SHA256_HEX_RE).nullable().optional(),
  installedSha256: z.string().regex(SHA256_HEX_RE).nullable().optional(),
  appQaRunId: z.string().min(1).max(200).nullable().optional(),
  deviceId: z.string().min(1).max(200).nullable().optional(),
  deviceName: z.string().min(1).max(200).nullable().optional(),
  osVersion: z.string().min(1).max(128).nullable().optional(),
  requiredTestIds: z.array(z.string().min(1).max(200)),
  tests: z.array(QaTestResult),
  failedStep: z.string().min(1).max(512).nullable().optional(),
  resultSha256: z.string().regex(SHA256_HEX_RE),
  artifactIds: z.array(Id),
});
export type QaNodeReportRequest = z.infer<typeof QaNodeReportRequest>;

/**
 * Overall display verdict across `requiredPlatforms` (§8.8):
 * `PASS` only when every required platform's latest attempt reported `PASS`;
 * otherwise precedence is `FAIL` > `BLOCKED` > `unknown` > `queued`.
 */
export function computeQaOverallVerdict(
  requiredPlatforms: readonly QaPlatform[],
  attempts: readonly Pick<QaAttempt, "platform" | "attempt" | "state" | "result">[],
): QaVerdict | "queued" {
  if (requiredPlatforms.length === 0) return "BLOCKED";

  const latestByPlatform = new Map<
    QaPlatform,
    Pick<QaAttempt, "platform" | "attempt" | "state" | "result">
  >();
  for (const item of attempts) {
    const prev = latestByPlatform.get(item.platform);
    if (!prev || item.attempt > prev.attempt) {
      latestByPlatform.set(item.platform, item);
    }
  }

  let hasFail = false;
  let hasBlocked = false;
  let hasUnknown = false;
  let allPass = true;

  for (const platform of requiredPlatforms) {
    const latest = latestByPlatform.get(platform);
    const status = latest?.state === "unknown" ? "unknown" : latest?.result?.status;
    if (status === "PASS") continue;
    allPass = false;
    if (status === "FAIL") hasFail = true;
    else if (status === "BLOCKED") hasBlocked = true;
    else if (status === "unknown") hasUnknown = true;
  }

  if (allPass) return "PASS";
  if (hasFail) return "FAIL";
  if (hasBlocked) return "BLOCKED";
  if (hasUnknown) return "unknown";
  return "queued";
}
