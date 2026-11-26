import { computeQaOverallVerdict } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  computeQaPayloadSha256,
  DEFAULT_QA_SUITE_CATALOG,
  formatAppQaRunId,
  mapAppQaStatus,
  verifyQaReportBinding,
} from "../src/qa/binding";

const COMMIT_A = "a".repeat(40);
const COMMIT_B = "b".repeat(40);
const ARTIFACT_SHA = "1".repeat(64);
const OTHER_SHA = "2".repeat(64);
const REQUEST_ID = "req-bind-1";

function baseExpected() {
  return {
    requestId: REQUEST_ID,
    platform: "android" as const,
    attempt: 1,
    expectedCommitSha: COMMIT_A,
    expectedSuiteVersion: "smoke-v1",
    expectedAppQaRunId: formatAppQaRunId(REQUEST_ID, "android", 1),
    catalogRequiredTestIds: ["launch-app", "home-banner-visible"],
    allowedDeviceIds: ["avd-pixel-8-qa"],
  };
}

function basePassingReport() {
  return {
    status: "PASS",
    code: null,
    builtCommitSha: COMMIT_A,
    artifactSha256: ARTIFACT_SHA,
    installedSha256: ARTIFACT_SHA,
    appQaRunId: formatAppQaRunId(REQUEST_ID, "android", 1),
    deviceId: "avd-pixel-8-qa",
    deviceName: "Pixel 8 QA",
    osVersion: "Android 15",
    requiredTestIds: ["launch-app", "home-banner-visible"],
    tests: [
      { id: "launch-app", status: "PASS", durationMs: 1200 },
      { id: "home-banner-visible", status: "PASS", durationMs: 800 },
    ],
    failedStep: null,
    reportedSuiteVersion: "smoke-v1",
  };
}

describe("QA binding & verdict verification (§8.4, §8.8)", () => {
  it("aligns default p0-smoke catalog with mobile app IDs and QA-0 smoke suite test ID", () => {
    const smoke = DEFAULT_QA_SUITE_CATALOG["p0-smoke"];
    expect(smoke?.platforms.android?.appId).toBe("com.agentflow.mobile");
    expect(smoke?.platforms.ios?.appId).toBe("app.agentflow.ios");
    expect(smoke?.platforms.android?.requiredTestIds).toEqual(["agentflow-launch-smoke"]);
    expect(smoke?.platforms.ios?.requiredTestIds).toEqual(["agentflow-launch-smoke"]);
  });

  it("maps app-qa statuses closed-world: PASS->PASS, FAIL->FAIL, everything else->BLOCKED", () => {
    expect(mapAppQaStatus("PASS")).toBe("PASS");
    expect(mapAppQaStatus("FAIL")).toBe("FAIL");
    expect(mapAppQaStatus("INCONCLUSIVE")).toBe("BLOCKED");
    expect(mapAppQaStatus("BLOCKED")).toBe("BLOCKED");
    expect(mapAppQaStatus("NOT_RUN")).toBe("BLOCKED");
    expect(mapAppQaStatus("SKIPPED")).toBe("BLOCKED");
    expect(mapAppQaStatus("UNEXPECTED_FUTURE_STATUS")).toBe("BLOCKED");
  });

  it("computes deterministic payload_sha256 regardless of requiredPlatforms input order", () => {
    const h1 = computeQaPayloadSha256({
      projectId: "proj-1",
      afRun: "run-1",
      commitSha: COMMIT_A,
      suiteId: "p0-smoke",
      suiteVersion: "smoke-v1",
      requiredPlatforms: ["ios", "android"],
    });
    const h2 = computeQaPayloadSha256({
      projectId: "proj-1",
      afRun: "run-1",
      commitSha: COMMIT_A,
      suiteId: "p0-smoke",
      suiteVersion: "smoke-v1",
      requiredPlatforms: ["android", "ios"],
    });
    expect(h1).toBe(h2);
    expect(h1).toMatch(/^[0-9a-f]{64}$/);
  });

  it("returns PASS when full build/install/run-id/device/required-tests chain is valid", () => {
    const outcome = verifyQaReportBinding(baseExpected(), basePassingReport());
    expect(outcome.verdict).toBe("PASS");
    expect(outcome.code).toBeNull();
    expect(outcome.failedStep).toBeNull();
    expect(outcome.normalizedTests).toEqual([
      { id: "launch-app", status: "PASS", durationMs: 1200 },
      { id: "home-banner-visible", status: "PASS", durationMs: 800 },
    ]);
  });

  it("returns BLOCKED(binding_mismatch) when installed_sha256 differs from artifact_sha256", () => {
    const outcome = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      installedSha256: OTHER_SHA,
    });
    expect(outcome.verdict).toBe("BLOCKED");
    expect(outcome.code).toBe("binding_mismatch");
  });

  it("returns BLOCKED(binding_mismatch) when installed_sha256 or artifact_sha256 is missing", () => {
    const missingInstalled = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      installedSha256: null,
    });
    expect(missingInstalled.verdict).toBe("BLOCKED");
    expect(missingInstalled.code).toBe("binding_mismatch");

    const missingArtifact = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      artifactSha256: null,
    });
    expect(missingArtifact.verdict).toBe("BLOCKED");
    expect(missingArtifact.code).toBe("binding_mismatch");
  });

  it("returns BLOCKED(binding_mismatch) when builtCommitSha, appQaRunId, or device does not match", () => {
    const wrongCommit = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      builtCommitSha: COMMIT_B,
    });
    expect(wrongCommit.verdict).toBe("BLOCKED");
    expect(wrongCommit.code).toBe("binding_mismatch");

    const wrongRunId = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      appQaRunId: "dq-other-android-1",
    });
    expect(wrongRunId.verdict).toBe("BLOCKED");
    expect(wrongRunId.code).toBe("binding_mismatch");

    const wrongDevice = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      deviceId: "personal-phone-123",
    });
    expect(wrongDevice.verdict).toBe("BLOCKED");
    expect(wrongDevice.code).toBe("binding_mismatch");

    const missingOs = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      osVersion: "",
    });
    expect(missingOs.verdict).toBe("BLOCKED");
    expect(missingOs.code).toBe("binding_mismatch");
  });

  it("returns BLOCKED when requiredTestIds is empty (0 required tests)", () => {
    const outcome = verifyQaReportBinding(
      { ...baseExpected(), catalogRequiredTestIds: [] },
      { ...basePassingReport(), requiredTestIds: [], tests: [] },
    );
    expect(outcome.verdict).toBe("BLOCKED");
    expect(outcome.code).toBe("missing_required_tests");

    const reportEmpty = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      requiredTestIds: [],
      tests: [],
    });
    expect(reportEmpty.verdict).toBe("BLOCKED");
    expect(reportEmpty.code).toBe("missing_required_tests");
  });

  it("returns BLOCKED when a required test is missing or catalog list mismatches", () => {
    const missingTest = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      tests: [{ id: "launch-app", status: "PASS" }],
    });
    expect(missingTest.verdict).toBe("BLOCKED");
    expect(missingTest.code).toBe("missing_required_test");

    const catalogMismatch = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      requiredTestIds: ["launch-app"],
    });
    expect(catalogMismatch.verdict).toBe("BLOCKED");
    expect(catalogMismatch.code).toBe("required_tests_mismatch");
  });

  it("returns BLOCKED on suite_version mismatch or non-PASS/FAIL test statuses", () => {
    const suiteMismatch = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      reportedSuiteVersion: "smoke-v99",
    });
    expect(suiteMismatch.verdict).toBe("BLOCKED");
    expect(suiteMismatch.code).toBe("suite_mismatch");

    const skipped = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      tests: [
        { id: "launch-app", status: "PASS" },
        { id: "home-banner-visible", status: "SKIPPED" },
      ],
    });
    expect(skipped.verdict).toBe("BLOCKED");
    expect(skipped.normalizedTests[1]?.status).toBe("BLOCKED");
  });

  it("returns FAIL with failedStep when a required test fails on a valid bound build", () => {
    const failed = verifyQaReportBinding(baseExpected(), {
      ...basePassingReport(),
      status: "FAIL",
      failedStep: "home-banner-visible: assert text",
      tests: [
        { id: "launch-app", status: "PASS" },
        { id: "home-banner-visible", status: "FAIL", message: "Banner missing" },
      ],
    });
    expect(failed.verdict).toBe("FAIL");
    expect(failed.failedStep).toBe("home-banner-visible: assert text");
  });

  it("preserves BLOCKED status and code for pre-build/device-unavailable reports", () => {
    const interrupted = verifyQaReportBinding(baseExpected(), {
      status: "BLOCKED",
      code: "interrupted",
      builtCommitSha: COMMIT_A,
      artifactSha256: null,
      installedSha256: null,
      appQaRunId: null,
      deviceId: null,
      deviceName: null,
      osVersion: null,
      requiredTestIds: [],
      tests: [],
      failedStep: "reconcile_on_startup",
    });
    expect(interrupted.verdict).toBe("BLOCKED");
    expect(interrupted.code).toBe("interrupted");
  });

  it("computes overall verdict strictly across all required platforms (§8.8)", () => {
    const baseResult = (status: "PASS" | "FAIL" | "BLOCKED" | "unknown") => ({
      status,
      builtCommitSha: COMMIT_A,
      requiredTestIds: ["launch-app"],
      tests: [{ id: "launch-app", status }],
      resultSha256: ARTIFACT_SHA,
      isAfRunDone: false as const,
    });

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [
          { platform: "android", attempt: 1, state: "reported", result: baseResult("PASS") },
          { platform: "ios", attempt: 1, state: "reported", result: baseResult("PASS") },
        ],
      ),
    ).toBe("PASS");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [
          { platform: "android", attempt: 1, state: "reported", result: baseResult("PASS") },
          { platform: "ios", attempt: 1, state: "reported", result: baseResult("BLOCKED") },
        ],
      ),
    ).toBe("BLOCKED");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [
          { platform: "android", attempt: 1, state: "reported", result: baseResult("FAIL") },
          { platform: "ios", attempt: 1, state: "reported", result: baseResult("BLOCKED") },
        ],
      ),
    ).toBe("FAIL");

    expect(
      computeQaOverallVerdict(
        ["android", "ios"],
        [
          { platform: "android", attempt: 1, state: "reported", result: baseResult("FAIL") },
          { platform: "android", attempt: 2, state: "reported", result: baseResult("PASS") },
          { platform: "ios", attempt: 1, state: "reported", result: baseResult("PASS") },
        ],
      ),
    ).toBe("PASS");
  });
});
