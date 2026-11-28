import { z } from "zod";
import { Id } from "./common";
import { QaJobState, QaPlatform, QaRequestState, QaVerdict } from "./qa";

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const GIT_COMMIT_SHA_RE = /^[0-9a-f]{7,40}$/i;
const SUMMARY_CODE_RE = /^[A-Za-z0-9_.-]{1,64}$/;
const SUMMARY_TEST_ID_RE = /^[A-Za-z0-9_.:/-]{1,120}$/;

export const GetQaRequestInputSchema = z.strictObject({
  requestId: Id,
});
export type GetQaRequestInput = z.infer<typeof GetQaRequestInputSchema>;

export const QaSummaryIntegritySchema = z.enum(["ok", "state_result_conflict"]);
export type QaSummaryIntegrity = z.infer<typeof QaSummaryIntegritySchema>;

export const QaSummaryAttemptStateSchema = z.union([QaJobState, z.literal("none")]);
export type QaSummaryAttemptState = z.infer<typeof QaSummaryAttemptStateSchema>;

export const QaSummaryTestsSchema = z.strictObject({
  total: z.int().nonnegative(),
  pass: z.int().nonnegative(),
  fail: z.int().nonnegative(),
  blocked: z.int().nonnegative(),
  unknown: z.int().nonnegative(),
  failedRequiredIds: z.array(z.string().regex(SUMMARY_TEST_ID_RE)).max(10),
  omittedFailedCount: z.int().nonnegative(),
});
export type QaSummaryTests = z.infer<typeof QaSummaryTestsSchema>;

export const QaSummaryEvidenceSchema = z.strictObject({
  resultSha256: z.string().regex(SHA256_HEX_RE).nullable(),
  builtCommitSha: z.string().regex(GIT_COMMIT_SHA_RE).nullable(),
});
export type QaSummaryEvidence = z.infer<typeof QaSummaryEvidenceSchema>;

export const QaPlatformSummarySchema = z.strictObject({
  platform: QaPlatform,
  attempt: z.int().positive().nullable(),
  state: QaSummaryAttemptStateSchema,
  verdict: QaVerdict.nullable(),
  integrity: QaSummaryIntegritySchema,
  code: z.string().regex(SUMMARY_CODE_RE).nullable(),
  hasFailedStep: z.boolean(),
  tests: QaSummaryTestsSchema,
  evidence: QaSummaryEvidenceSchema,
});
export type QaPlatformSummary = z.infer<typeof QaPlatformSummarySchema>;

export const QaSummaryOverallVerdictSchema = z.union([
  QaVerdict,
  z.literal("queued"),
  z.literal("integrity_error"),
]);
export type QaSummaryOverallVerdict = z.infer<typeof QaSummaryOverallVerdictSchema>;

export const QaSummaryOverallSchema = z.strictObject({
  verdict: QaSummaryOverallVerdictSchema,
  undeterminedPlatforms: z.array(QaPlatform),
});
export type QaSummaryOverall = z.infer<typeof QaSummaryOverallSchema>;

export const QaRequestSummarySchema = z.strictObject({
  requestId: Id,
  commitSha: z.string().regex(GIT_COMMIT_SHA_RE),
  suiteId: z.string().min(1).max(128),
  suiteVersion: z.string().min(1).max(128),
  requiredPlatforms: z.array(QaPlatform).min(1),
  requestState: QaRequestState,
  executionApproved: z.boolean(),
  platforms: z.array(QaPlatformSummarySchema).min(1),
  overall: QaSummaryOverallSchema,
  isAfRunDone: z.literal(false),
});
export type QaRequestSummary = z.infer<typeof QaRequestSummarySchema>;
