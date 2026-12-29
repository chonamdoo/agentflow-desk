import { describe, expect, it } from "vitest";
import {
  Capabilities,
  CapabilityId,
  capabilityState,
  evaluateManualWorkerSelection,
  FixedMacExecutor,
  hasActiveApprovedExecutor,
  isCloudWebWorkerRole,
  isExecutorAllowedForRole,
  isMacDeviceWorkerRole,
  REQUIRED_CAPABILITIES_BY_EXECUTOR,
  type RemoteApprovedPlan,
  type RemoteWorkerSummary,
  RemoteWorkLeasesResponse,
  RemoteWorkPlansResponse,
  RemoteWorkStatusResponse,
  recommendRemoteWorker,
} from "../src";

const macQaWorker: RemoteWorkerSummary = {
  nodeId: "mac-qa-1",
  role: "mac_qa_node",
  hostKeyEpoch: 2,
  deviceKeyEpoch: 1,
  permissionEpoch: 1,
  capabilities: ["macos", "xcode", "ios_simulator"],
  allowedExecutors: ["ios.simulator.qa"],
  online: true,
  lastHeartbeatMs: 1_000,
  expiresAtMs: 60_000,
};

const macBuildWorker: RemoteWorkerSummary = {
  nodeId: "mac-build-1",
  role: "mac_worker",
  hostKeyEpoch: 2,
  deviceKeyEpoch: 1,
  permissionEpoch: 1,
  capabilities: ["macos", "xcode", "gpui"],
  allowedExecutors: ["macos.gpui.build", "macos.gpui.test"],
  online: true,
  lastHeartbeatMs: 1_000,
  expiresAtMs: 60_000,
};

const cloudWorker: RemoteWorkerSummary = {
  nodeId: "cloud-1",
  role: "cloud_sandbox",
  hostKeyEpoch: 2,
  deviceKeyEpoch: 1,
  permissionEpoch: 1,
  capabilities: ["linux", "rust", "web_e2e"],
  allowedExecutors: [],
  online: true,
  lastHeartbeatMs: 1_000,
  expiresAtMs: 60_000,
};

const basePlan: RemoteApprovedPlan = {
  hostId: "host-canonical-1",
  planId: "plan-1",
  projectId: "proj-1",
  planSha: "a".repeat(64),
  estopEpoch: 3,
  allowedExecutors: ["ios.simulator.qa"],
  allowedCommitSha: "b".repeat(40),
  ownerDeviceId: "owner-phone-1",
  ownerKeyEpoch: 1,
  issuedAtMs: 1_000,
  expiresAtMs: 100_000,
  signatureHex: "c".repeat(128),
  status: "active",
  revokedAtMs: null,
  createdAtMs: 1_000,
  updatedAtMs: 1_000,
};

describe("remote-work contract", () => {
  it("reserves remote.encrypted as unavailable by default", () => {
    expect(CapabilityId.options).toContain("remote.encrypted");
    const caps = Capabilities.parse({ schema: 1, items: {} });
    expect(capabilityState(caps, "remote.encrypted")).toEqual({
      state: "unavailable",
      reason: "not_built",
    });
  });

  it("parses status, plans, and leases with isAfRunDone locked to false", () => {
    const status = RemoteWorkStatusResponse.parse({
      enabled: true,
      hostId: "host-canonical-1",
      hostKeyEpoch: 2,
      workers: [cloudWorker, macQaWorker],
      leaseCounts: { total: 1, active: 0, queued: 0, unknown: 0 },
      isAfRunDone: false,
    });
    expect(status.workers).toHaveLength(2);
    expect(() =>
      RemoteWorkStatusResponse.parse({
        ...status,
        isAfRunDone: true,
      }),
    ).toThrow();

    expect(
      RemoteWorkPlansResponse.parse({ plans: [basePlan], isAfRunDone: false }).plans,
    ).toHaveLength(1);

    const leasePayload = {
      hostId: "host-canonical-1",
      isAfRunDone: false,
      leases: [
        {
          leaseId: "lease-1",
          hostId: "host-canonical-1",
          coordinatorHostId: "host-canonical-1",
          coordinatorKeyEpoch: 2,
          targetNodeId: "mac-qa-1",
          requestId: "req-1",
          platform: "ios",
          attempt: 1,
          planId: "plan-1",
          planSha: "a".repeat(64),
          projectId: "proj-1",
          sliceId: "slice-1",
          executor: "ios.simulator.qa",
          commitSha: "b".repeat(40),
          bundleSha256: "d".repeat(64),
          bundleMaxBytes: 1024,
          sessionId: "sess-1",
          issuedAtMs: 1_000,
          expiresAtMs: 60_000,
          state: "reported",
          stopRequested: false,
          resultResponseId: "resp-1",
          resultSha256: "e".repeat(64),
          resultPassed: true,
          resultRecordedAtMs: 2_000,
          terminalReason: null,
          ownedPaths: ["app/"],
          evidence: [],
          isAfRunDone: false,
          createdAtMs: 1_000,
          updatedAtMs: 2_000,
        },
      ],
    };
    expect(RemoteWorkLeasesResponse.parse(leasePayload).leases[0]?.state).toBe("reported");
    expect(() =>
      RemoteWorkLeasesResponse.parse({
        ...leasePayload,
        leases: [{ ...leasePayload.leases[0], isAfRunDone: true }],
      }),
    ).toThrow();
  });

  it("never allows any FixedMacExecutor on cloud_sandbox and enforces role executors", () => {
    expect(isCloudWebWorkerRole("cloud_sandbox")).toBe(true);
    expect(isMacDeviceWorkerRole("cloud_sandbox")).toBe(false);
    for (const executor of FixedMacExecutor.options) {
      expect(isExecutorAllowedForRole("cloud_sandbox", executor)).toBe(false);
      expect(REQUIRED_CAPABILITIES_BY_EXECUTOR[executor].length).toBeGreaterThan(0);
    }
    expect(isMacDeviceWorkerRole("mac_qa_node")).toBe(true);
    expect(isMacDeviceWorkerRole("mac_worker")).toBe(true);
    expect(isMacDeviceWorkerRole("mac_surface")).toBe(true);
    expect(isExecutorAllowedForRole("mac_qa_node", "ios.simulator.qa")).toBe(true);
    expect(isExecutorAllowedForRole("mac_qa_node", "macos.gpui.build")).toBe(false);
    expect(isExecutorAllowedForRole("mac_worker", "macos.gpui.build")).toBe(true);
    expect(isExecutorAllowedForRole("mac_worker", "ios.simulator.qa")).toBe(false);
  });

  it("enforces required executor capabilities, expiry, plan coverage, and no fallback", () => {
    expect(
      recommendRemoteWorker({
        lane: "cloud_web",
        workers: [cloudWorker, macQaWorker],
        requiredCapabilities: ["web_e2e"],
        nowMs: 10_000,
      }),
    ).toEqual({ recommended: null, reason: "no_executor_contract" });

    expect(
      recommendRemoteWorker({
        lane: "mac_device",
        workers: [{ ...macQaWorker, online: false }, cloudWorker],
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ recommended: null, reason: "no_online_worker" });

    expect(
      recommendRemoteWorker({
        lane: "mac_device",
        workers: [macQaWorker],
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 70_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ recommended: null, reason: "worker_expired" });

    expect(
      recommendRemoteWorker({
        lane: "mac_device",
        workers: [{ ...macQaWorker, capabilities: ["macos", "xcode"] }],
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ recommended: null, reason: "capability_mismatch" });

    expect(
      recommendRemoteWorker({
        lane: "mac_device",
        workers: [macBuildWorker, macQaWorker],
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: false,
      }),
    ).toEqual({ recommended: null, reason: "plan_not_approved" });

    expect(
      recommendRemoteWorker({
        lane: "mac_device",
        workers: [macBuildWorker, macQaWorker],
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ recommended: macQaWorker, reason: "matched" });

    expect(
      evaluateManualWorkerSelection({
        lane: "mac_device",
        worker: macQaWorker,
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 70_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ eligible: false, reason: "worker_expired" });

    expect(
      evaluateManualWorkerSelection({
        lane: "mac_device",
        worker: macQaWorker,
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: false,
      }),
    ).toEqual({ eligible: false, reason: "plan_not_approved" });

    expect(
      evaluateManualWorkerSelection({
        lane: "mac_device",
        worker: { ...macQaWorker, capabilities: ["macos"] },
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ eligible: false, reason: "capability_mismatch" });

    expect(
      evaluateManualWorkerSelection({
        lane: "mac_device",
        worker: macQaWorker,
        requiredCapabilities: [],
        requiredExecutor: "ios.simulator.qa",
        nowMs: 10_000,
        executorCoveredByPlan: true,
      }),
    ).toEqual({ eligible: true, reason: "matched" });
  });

  it("checks active unrevoked non-expired approval plans for executors", () => {
    expect(hasActiveApprovedExecutor([basePlan], "ios.simulator.qa", 50_000)).toBe(true);
    expect(hasActiveApprovedExecutor([basePlan], "ios.simulator.qa", 120_000)).toBe(false);
    expect(hasActiveApprovedExecutor([basePlan], "macos.gpui.build", 50_000)).toBe(false);
    expect(
      hasActiveApprovedExecutor(
        [{ ...basePlan, status: "revoked", revokedAtMs: 5_000 }],
        "ios.simulator.qa",
        50_000,
      ),
    ).toBe(false);
  });
});
