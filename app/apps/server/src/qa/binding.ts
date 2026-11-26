import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import type { QaPlatform, QaTestResult, QaVerdict } from "@codeden/contracts";

const SHA256_HEX_RE = /^[0-9a-f]{64}$/i;
const GIT_COMMIT_SHA_RE = /^[0-9a-f]{7,40}$/i;

export interface QaSuitePlatformConfig {
  readonly appId: string;
  readonly deviceId: string;
  readonly deviceName?: string;
  readonly buildArgv?: readonly string[];
  readonly artifactPath?: string;
  readonly requiredTestIds: readonly string[];
}

export interface QaSuiteCatalogEntry {
  readonly suiteId: string;
  readonly suiteVersion: string;
  readonly repoPath?: string;
  readonly platforms: Partial<Record<QaPlatform, QaSuitePlatformConfig>>;
}

export type QaSuiteCatalog = Readonly<Record<string, QaSuiteCatalogEntry>>;

export const DEFAULT_QA_SUITE_CATALOG: QaSuiteCatalog = {
  "p0-smoke": {
    suiteId: "p0-smoke",
    suiteVersion: "p0-smoke-v1",
    platforms: {
      android: {
        appId: "com.agentflow.mobile",
        deviceId: "avd-agentflow-qa",
        deviceName: "AgentFlow Android QA AVD",
        requiredTestIds: ["launch-app", "home-screen-visible"],
      },
      ios: {
        appId: "com.agentflow.mobile.ios",
        deviceId: "sim-agentflow-qa",
        deviceName: "AgentFlow iOS QA Simulator",
        requiredTestIds: ["launch-app", "home-screen-visible"],
      },
    },
  },
};

export function loadQaSuiteCatalog(filePath: string): QaSuiteCatalog {
  if (!existsSync(filePath)) return DEFAULT_QA_SUITE_CATALOG;
  const raw: unknown = JSON.parse(readFileSync(filePath, "utf8"));
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return DEFAULT_QA_SUITE_CATALOG;
  }
  return raw as QaSuiteCatalog;
}

export interface QaPayloadHashInput {
  readonly projectId: string;
  readonly afRun: string;
  readonly commitSha: string;
  readonly suiteId: string;
  readonly suiteVersion: string;
  readonly requiredPlatforms: readonly QaPlatform[];
}

export function normalizeRequiredPlatforms(platforms: readonly QaPlatform[]): QaPlatform[] {
  const unique = new Set<QaPlatform>();
  for (const platform of platforms) {
    unique.add(platform);
  }
  return [...unique].sort();
}

/** Deterministic SHA-256 over the approval-bound QA request payload (§8.4). */
export function computeQaPayloadSha256(input: QaPayloadHashInput): string {
  const canonical = JSON.stringify({
    projectId: input.projectId,
    afRun: input.afRun,
    commitSha: input.commitSha.toLowerCase(),
    suiteId: input.suiteId,
    suiteVersion: input.suiteVersion,
    requiredPlatforms: normalizeRequiredPlatforms(input.requiredPlatforms),
  });
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

export function computeQaResultSha256(payload: unknown): string {
  return createHash("sha256").update(JSON.stringify(payload), "utf8").digest("hex");
}

/** Canonical `app-qa --run-id` binding a test execution to one attempt (§8.4). */
export function formatAppQaRunId(requestId: string, platform: QaPlatform, attempt: number): string {
  return `dq-${requestId}-${platform}-${attempt}`;
}

/** Closed-world mapping from `app-qa` status values to Desk `QaVerdict` (§8.8). */
export function mapAppQaStatus(rawStatus: string): QaVerdict {
  if (rawStatus === "PASS") return "PASS";
  if (rawStatus === "FAIL") return "FAIL";
  return "BLOCKED";
}

/** Verifies that the binary installed on the target device matches the built artifact (§8.4). */
export function isInstalledArtifactBound(
  artifactSha256: string | null | undefined,
  installedSha256: string | null | undefined,
): boolean {
  if (!artifactSha256 || !installedSha256) return false;
  if (!SHA256_HEX_RE.test(artifactSha256) || !SHA256_HEX_RE.test(installedSha256)) return false;
  return artifactSha256.toLowerCase() === installedSha256.toLowerCase();
}

export interface QaBindingExpectation {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly expectedCommitSha: string;
  readonly expectedSuiteVersion?: string;
  readonly expectedAppQaRunId: string;
  readonly catalogRequiredTestIds?: readonly string[];
  readonly allowedDeviceIds?: readonly string[];
}

export interface QaRawTestResult {
  readonly id: string;
  readonly status: string;
  readonly message?: string;
  readonly durationMs?: number;
}

export interface QaReportBindingInput {
  readonly status: string;
  readonly code?: string | null;
  readonly builtCommitSha?: string | null;
  readonly artifactSha256?: string | null;
  readonly installedSha256?: string | null;
  readonly appQaRunId?: string | null;
  readonly deviceId?: string | null;
  readonly deviceName?: string | null;
  readonly osVersion?: string | null;
  readonly requiredTestIds: readonly string[];
  readonly tests: readonly QaRawTestResult[];
  readonly failedStep?: string | null;
  readonly reportedSuiteVersion?: string | null;
}

export interface QaBindingVerification {
  readonly verdict: QaVerdict;
  readonly code: string | null;
  readonly normalizedTests: readonly QaTestResult[];
  readonly failedStep: string | null;
}

function sameUniqueSet(a: readonly string[], b: readonly string[]): boolean {
  const setA = new Set(a);
  const setB = new Set(b);
  if (setA.size !== setB.size) return false;
  for (const item of setA) {
    if (!setB.has(item)) return false;
  }
  return true;
}

function hasValidDeviceMetadata(
  report: QaReportBindingInput,
  allowedDeviceIds?: readonly string[],
): boolean {
  const deviceId = report.deviceId?.trim() ?? "";
  const deviceName = report.deviceName?.trim() ?? "";
  const osVersion = report.osVersion?.trim() ?? "";
  if (deviceId.length === 0 || deviceName.length === 0 || osVersion.length === 0) {
    return false;
  }
  if (allowedDeviceIds && allowedDeviceIds.length > 0 && !allowedDeviceIds.includes(deviceId)) {
    return false;
  }
  return true;
}

/**
 * Verifies the full build/install/device/catalog chain (§8.4, §8.8) before accepting a verdict.
 * Any broken binding, missing required test, or empty required test list downgrades to `BLOCKED`.
 */
export function verifyQaReportBinding(
  expected: QaBindingExpectation,
  report: QaReportBindingInput,
): QaBindingVerification {
  const normalizedTests: QaTestResult[] = report.tests.map((test) => ({
    id: test.id,
    status: mapAppQaStatus(test.status),
    ...(test.message !== undefined ? { message: test.message } : {}),
    ...(test.durationMs !== undefined ? { durationMs: test.durationMs } : {}),
  }));

  const mappedStatus = mapAppQaStatus(report.status);
  if (mappedStatus === "BLOCKED") {
    return {
      verdict: "BLOCKED",
      code: report.code?.trim() || "runner_blocked",
      normalizedTests,
      failedStep: report.failedStep ?? null,
    };
  }

  if (
    expected.expectedSuiteVersion &&
    report.reportedSuiteVersion &&
    report.reportedSuiteVersion !== expected.expectedSuiteVersion
  ) {
    return {
      verdict: "BLOCKED",
      code: "suite_mismatch",
      normalizedTests,
      failedStep: report.failedStep ?? null,
    };
  }

  if (
    report.requiredTestIds.length === 0 ||
    (expected.catalogRequiredTestIds !== undefined && expected.catalogRequiredTestIds.length === 0)
  ) {
    return {
      verdict: "BLOCKED",
      code: "missing_required_tests",
      normalizedTests,
      failedStep: report.failedStep ?? null,
    };
  }

  if (
    expected.catalogRequiredTestIds !== undefined &&
    !sameUniqueSet(report.requiredTestIds, expected.catalogRequiredTestIds)
  ) {
    return {
      verdict: "BLOCKED",
      code: "required_tests_mismatch",
      normalizedTests,
      failedStep: report.failedStep ?? null,
    };
  }

  const builtCommitSha = report.builtCommitSha?.trim() ?? "";
  const commitMatches =
    GIT_COMMIT_SHA_RE.test(builtCommitSha) &&
    builtCommitSha.toLowerCase() === expected.expectedCommitSha.toLowerCase();
  const artifactBound = isInstalledArtifactBound(report.artifactSha256, report.installedSha256);
  const runIdMatches = report.appQaRunId === expected.expectedAppQaRunId;
  const deviceValid = hasValidDeviceMetadata(report, expected.allowedDeviceIds);

  if (!commitMatches || !artifactBound || !runIdMatches || !deviceValid) {
    return {
      verdict: "BLOCKED",
      code: "binding_mismatch",
      normalizedTests,
      failedStep: report.failedStep ?? null,
    };
  }

  const testById = new Map<string, QaTestResult>();
  for (const test of normalizedTests) {
    testById.set(test.id, test);
  }

  let firstFailedId: string | null = null;
  let firstBlockedId: string | null = null;
  for (const reqId of report.requiredTestIds) {
    const matched = testById.get(reqId);
    if (!matched) {
      return {
        verdict: "BLOCKED",
        code: "missing_required_test",
        normalizedTests,
        failedStep: report.failedStep ?? reqId,
      };
    }
    if (matched.status === "FAIL" && firstFailedId === null) {
      firstFailedId = reqId;
    } else if (matched.status !== "PASS" && firstBlockedId === null) {
      firstBlockedId = reqId;
    }
  }

  if (firstFailedId !== null) {
    return {
      verdict: "FAIL",
      code: report.code ?? "test_failed",
      normalizedTests,
      failedStep: report.failedStep ?? firstFailedId,
    };
  }

  if (firstBlockedId !== null) {
    return {
      verdict: "BLOCKED",
      code: report.code ?? "required_test_blocked",
      normalizedTests,
      failedStep: report.failedStep ?? firstBlockedId,
    };
  }

  if (mappedStatus === "FAIL") {
    return {
      verdict: "FAIL",
      code: report.code ?? "test_failed",
      normalizedTests,
      failedStep: report.failedStep ?? null,
    };
  }

  return {
    verdict: "PASS",
    code: null,
    normalizedTests,
    failedStep: null,
  };
}
