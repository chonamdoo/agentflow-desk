import { z } from "zod";

export const WorkerCapabilityTag = z.enum([
  "macos",
  "xcode",
  "ios_simulator",
  "android_emulator",
  "gpui",
  "linux",
  "rust",
  "web_e2e",
]);
export type WorkerCapabilityTag = z.infer<typeof WorkerCapabilityTag>;

export const FixedMacExecutor = z.enum([
  "macos.gpui.build",
  "macos.gpui.test",
  "ios.simulator.build",
  "ios.simulator.qa",
  "android.emulator.build",
  "android.emulator.qa",
]);
export type FixedMacExecutor = z.infer<typeof FixedMacExecutor>;

export const FixedCloudExecutor = z.enum(["cloud.web.e2e"]);
export type FixedCloudExecutor = z.infer<typeof FixedCloudExecutor>;

export const RemoteLeaseExecutor = z.union([FixedMacExecutor, FixedCloudExecutor]);
export type RemoteLeaseExecutor = z.infer<typeof RemoteLeaseExecutor>;

export const WorkerNodeRole = z.enum(["mac_worker", "mac_qa_node", "mac_surface", "cloud_sandbox"]);
export type WorkerNodeRole = z.infer<typeof WorkerNodeRole>;

export const RemoteApprovedPlanStatus = z.enum(["active", "revoked", "expired"]);
export type RemoteApprovedPlanStatus = z.infer<typeof RemoteApprovedPlanStatus>;

export const RemoteWorkLeaseState = z.enum([
  "leased",
  "running",
  "reported",
  "queued",
  "unknown",
  "cancelled",
]);
export type RemoteWorkLeaseState = z.infer<typeof RemoteWorkLeaseState>;

export const RemoteWorkerSummary = z.object({
  nodeId: z.string().min(1),
  role: WorkerNodeRole,
  hostKeyEpoch: z.number().int().nonnegative(),
  deviceKeyEpoch: z.number().int().nonnegative(),
  permissionEpoch: z.number().int().nonnegative(),
  capabilities: z.array(WorkerCapabilityTag),
  allowedExecutors: z.array(FixedMacExecutor),
  online: z.boolean(),
  lastHeartbeatMs: z.number().int().nonnegative(),
  expiresAtMs: z.number().int().nonnegative(),
});
export type RemoteWorkerSummary = z.infer<typeof RemoteWorkerSummary>;

export const RemoteCloudWorkerSummary = z.object({
  nodeId: z.string().min(1),
  role: z.literal("cloud_sandbox"),
  hostKeyEpoch: z.number().int().nonnegative(),
  deviceKeyEpoch: z.number().int().nonnegative(),
  permissionEpoch: z.number().int().nonnegative(),
  capabilities: z.array(WorkerCapabilityTag),
  allowedExecutors: z.array(FixedCloudExecutor),
  online: z.boolean(),
  lastHeartbeatMs: z.number().int().nonnegative(),
  expiresAtMs: z.number().int().nonnegative(),
});
export type RemoteCloudWorkerSummary = z.infer<typeof RemoteCloudWorkerSummary>;

export const RemoteWorkLeaseCounts = z.object({
  total: z.number().int().nonnegative(),
  active: z.number().int().nonnegative(),
  queued: z.number().int().nonnegative(),
  unknown: z.number().int().nonnegative(),
});
export type RemoteWorkLeaseCounts = z.infer<typeof RemoteWorkLeaseCounts>;

export const RemoteWorkStatusResponse = z.object({
  enabled: z.boolean(),
  hostId: z.string().min(1),
  hostKeyEpoch: z.number().int().nonnegative(),
  workers: z.array(RemoteWorkerSummary),
  cloudWorkers: z.array(RemoteCloudWorkerSummary).optional(),
  leaseCounts: RemoteWorkLeaseCounts,
  isAfRunDone: z.literal(false),
});
export type RemoteWorkStatusResponse = z.infer<typeof RemoteWorkStatusResponse>;

export const RemoteApprovedPlan = z.object({
  hostId: z.string().min(1),
  planId: z.string().min(1),
  projectId: z.string().min(1),
  planSha: z.string().min(1),
  estopEpoch: z.number().int().nonnegative(),
  allowedExecutors: z.array(RemoteLeaseExecutor),
  allowedCommitSha: z.string().min(1),
  ownerDeviceId: z.string().min(1),
  ownerKeyEpoch: z.number().int().nonnegative(),
  issuedAtMs: z.number().int().nonnegative(),
  expiresAtMs: z.number().int().nonnegative(),
  signatureHex: z.string().min(1),
  status: RemoteApprovedPlanStatus,
  revokedAtMs: z.number().int().nonnegative().nullable().optional(),
  createdAtMs: z.number().int().nonnegative(),
  updatedAtMs: z.number().int().nonnegative(),
});
export type RemoteApprovedPlan = z.infer<typeof RemoteApprovedPlan>;

export const RemoteWorkPlansResponse = z.object({
  plans: z.array(RemoteApprovedPlan),
  isAfRunDone: z.literal(false),
});
export type RemoteWorkPlansResponse = z.infer<typeof RemoteWorkPlansResponse>;

export const RemoteLeaseEvidence = z.object({
  uploadId: z.string().min(1),
  leaseId: z.string().min(1),
  coordinatorHostId: z.string().min(1),
  authSessionId: z.string().min(1),
  nodeId: z.string().min(1),
  artifactRelPath: z.string().min(1),
  fileBytes: z.number().int().nonnegative(),
  fileSha256: z.string().min(1),
  chunkCount: z.number().int().nonnegative(),
  commitSha: z.string().min(1),
  bundleSha256: z.string().min(1),
  recordedAtMs: z.number().int().nonnegative(),
});
export type RemoteLeaseEvidence = z.infer<typeof RemoteLeaseEvidence>;

export const RemoteWorkLease = z.object({
  leaseId: z.string().min(1),
  hostId: z.string().min(1),
  coordinatorHostId: z.string().min(1),
  coordinatorKeyEpoch: z.number().int().nonnegative(),
  targetNodeId: z.string().min(1),
  requestId: z.string().min(1),
  platform: z.string().min(1),
  attempt: z.number().int().nonnegative(),
  planId: z.string().min(1),
  planSha: z.string().min(1),
  projectId: z.string().nullable().optional(),
  sliceId: z.string().min(1),
  executor: RemoteLeaseExecutor,
  commitSha: z.string().min(1),
  bundleSha256: z.string().min(1),
  bundleMaxBytes: z.number().int().nonnegative(),
  sessionId: z.string().min(1),
  issuedAtMs: z.number().int().nonnegative(),
  expiresAtMs: z.number().int().nonnegative(),
  state: RemoteWorkLeaseState,
  stopRequested: z.boolean(),
  resultResponseId: z.string().nullable().optional(),
  resultSha256: z.string().nullable().optional(),
  resultPassed: z.boolean().nullable().optional(),
  resultRecordedAtMs: z.number().int().nonnegative().nullable().optional(),
  terminalReason: z.string().nullable().optional(),
  ownedPaths: z.array(z.string()),
  evidence: z.array(RemoteLeaseEvidence),
  isAfRunDone: z.literal(false),
  createdAtMs: z.number().int().nonnegative(),
  updatedAtMs: z.number().int().nonnegative(),
});
export type RemoteWorkLease = z.infer<typeof RemoteWorkLease>;

export const RemoteWorkLeasesResponse = z.object({
  hostId: z.string().min(1),
  leases: z.array(RemoteWorkLease),
  isAfRunDone: z.literal(false),
});
export type RemoteWorkLeasesResponse = z.infer<typeof RemoteWorkLeasesResponse>;

export const RemoteWorkStopLeaseResponse = z.object({
  lease: RemoteWorkLease,
  isAfRunDone: z.literal(false),
});
export type RemoteWorkStopLeaseResponse = z.infer<typeof RemoteWorkStopLeaseResponse>;

export const RemoteWorkSweepResponse = z.object({
  hostId: z.string().min(1),
  requeued: z.number().int().nonnegative(),
  cancelled: z.number().int().nonnegative(),
  markedUnknown: z.number().int().nonnegative(),
  isAfRunDone: z.literal(false),
});
export type RemoteWorkSweepResponse = z.infer<typeof RemoteWorkSweepResponse>;

export type RemoteWorkLane = "cloud_web" | "mac_device";

export const CLOUD_WEB_CAPABILITY_TAGS: readonly WorkerCapabilityTag[] = [
  "linux",
  "rust",
  "web_e2e",
];

export const CLOUD_WEB_REQUIRED_CAPABILITIES: readonly WorkerCapabilityTag[] = ["linux", "web_e2e"];

export const MAC_DEVICE_CAPABILITY_TAGS: readonly WorkerCapabilityTag[] = [
  "macos",
  "xcode",
  "ios_simulator",
  "android_emulator",
  "gpui",
];

export const REQUIRED_CAPABILITIES_BY_EXECUTOR: Readonly<
  Record<FixedMacExecutor, readonly WorkerCapabilityTag[]>
> = {
  "macos.gpui.build": ["macos", "gpui"],
  "macos.gpui.test": ["macos", "gpui"],
  "ios.simulator.build": ["macos", "xcode", "ios_simulator"],
  "ios.simulator.qa": ["macos", "xcode", "ios_simulator"],
  "android.emulator.build": ["macos", "android_emulator"],
  "android.emulator.qa": ["macos", "android_emulator"],
};

const QA_EXECUTORS = new Set<FixedMacExecutor>(["ios.simulator.qa", "android.emulator.qa"]);
const BUILD_OR_TEST_EXECUTORS = new Set<FixedMacExecutor>([
  "macos.gpui.build",
  "macos.gpui.test",
  "ios.simulator.build",
  "android.emulator.build",
]);

export function isCloudWebWorkerRole(role: WorkerNodeRole): boolean {
  return role === "cloud_sandbox";
}

export function isMacDeviceWorkerRole(role: WorkerNodeRole): boolean {
  return role === "mac_worker" || role === "mac_qa_node" || role === "mac_surface";
}

export function isWorkerInLane(worker: Pick<RemoteWorkerSummary, "role">, lane: RemoteWorkLane) {
  return lane === "cloud_web"
    ? isCloudWebWorkerRole(worker.role)
    : isMacDeviceWorkerRole(worker.role);
}

export function isWorkerFresh(
  worker: Pick<RemoteWorkerSummary, "online" | "expiresAtMs">,
  nowMs: number,
): boolean {
  return worker.online && worker.expiresAtMs > nowMs;
}

export function isExecutorAllowedForRole(
  role: WorkerNodeRole,
  executor: FixedMacExecutor,
): boolean {
  if (role === "mac_qa_node") return QA_EXECUTORS.has(executor);
  if (role === "mac_worker") return BUILD_OR_TEST_EXECUTORS.has(executor);
  return false;
}

export function getRequiredCapabilitiesForExecutor(
  executor: FixedMacExecutor | null | undefined,
  extra: readonly WorkerCapabilityTag[] = [],
): readonly WorkerCapabilityTag[] {
  const merged = new Set<WorkerCapabilityTag>(extra);
  if (executor) {
    for (const cap of REQUIRED_CAPABILITIES_BY_EXECUTOR[executor]) {
      merged.add(cap);
    }
  }
  return Array.from(merged);
}

export function hasActiveApprovedExecutor(
  plans: readonly RemoteApprovedPlan[],
  executor: FixedMacExecutor,
  nowMs: number,
): boolean {
  return plans.some(
    (plan) =>
      plan.status === "active" &&
      !plan.revokedAtMs &&
      plan.expiresAtMs > nowMs &&
      plan.allowedExecutors.includes(executor),
  );
}

export type WorkerEligibilityReason =
  | "matched"
  | "no_executor_contract"
  | "no_workers_in_lane"
  | "no_online_worker"
  | "worker_expired"
  | "capability_mismatch"
  | "executor_not_allowed"
  | "plan_not_approved";

export interface WorkerRecommendationInput {
  readonly lane: RemoteWorkLane;
  readonly workers: readonly RemoteWorkerSummary[];
  readonly requiredCapabilities: readonly WorkerCapabilityTag[];
  readonly requiredExecutor?: FixedMacExecutor | null;
  readonly nowMs: number;
  readonly executorCoveredByPlan?: boolean;
}

export interface WorkerRecommendationResult {
  readonly recommended: RemoteWorkerSummary | null;
  readonly reason: WorkerEligibilityReason;
}

export function evaluateManualWorkerSelection(input: {
  readonly lane: RemoteWorkLane;
  readonly worker: RemoteWorkerSummary | RemoteCloudWorkerSummary | null;
  readonly requiredCapabilities: readonly WorkerCapabilityTag[];
  readonly requiredExecutor?: FixedMacExecutor | null;
  readonly nowMs: number;
  readonly executorCoveredByPlan?: boolean;
}): { readonly eligible: boolean; readonly reason: WorkerEligibilityReason | "no_selection" } {
  if (!input.worker) {
    return { eligible: false, reason: "no_selection" };
  }
  if (input.lane === "cloud_web") {
    return { eligible: false, reason: "no_executor_contract" };
  }
  if (!isWorkerInLane(input.worker, input.lane)) {
    return { eligible: false, reason: "no_workers_in_lane" };
  }
  if (input.worker.role === "cloud_sandbox") {
    return { eligible: false, reason: "no_workers_in_lane" };
  }
  if (!input.worker.online) {
    return { eligible: false, reason: "no_online_worker" };
  }
  if (input.worker.expiresAtMs <= input.nowMs) {
    return { eligible: false, reason: "worker_expired" };
  }
  const requiredCaps = getRequiredCapabilitiesForExecutor(
    input.requiredExecutor,
    input.requiredCapabilities,
  );
  if (!requiredCaps.every((cap) => input.worker?.capabilities.includes(cap))) {
    return { eligible: false, reason: "capability_mismatch" };
  }
  if (
    input.requiredExecutor &&
    (!isExecutorAllowedForRole(input.worker.role, input.requiredExecutor) ||
      !input.worker.allowedExecutors.includes(input.requiredExecutor))
  ) {
    return { eligible: false, reason: "executor_not_allowed" };
  }
  if (input.requiredExecutor && input.executorCoveredByPlan === false) {
    return { eligible: false, reason: "plan_not_approved" };
  }
  return { eligible: true, reason: "matched" };
}

export function recommendRemoteWorker(
  input: WorkerRecommendationInput,
): WorkerRecommendationResult {
  if (input.lane === "cloud_web") {
    return { recommended: null, reason: "no_executor_contract" };
  }
  const laneWorkers = input.workers.filter((worker) => isWorkerInLane(worker, input.lane));
  if (laneWorkers.length === 0) {
    return { recommended: null, reason: "no_workers_in_lane" };
  }
  const onlineWorkers = laneWorkers.filter((worker) => worker.online);
  if (onlineWorkers.length === 0) {
    return { recommended: null, reason: "no_online_worker" };
  }
  const freshWorkers = onlineWorkers.filter((worker) => worker.expiresAtMs > input.nowMs);
  if (freshWorkers.length === 0) {
    return { recommended: null, reason: "worker_expired" };
  }
  const requiredCaps = getRequiredCapabilitiesForExecutor(
    input.requiredExecutor,
    input.requiredCapabilities,
  );
  const capMatched = freshWorkers.filter((worker) =>
    requiredCaps.every((cap) => worker.capabilities.includes(cap)),
  );
  if (capMatched.length === 0) {
    return { recommended: null, reason: "capability_mismatch" };
  }
  const executor = input.requiredExecutor;
  const eligible = executor
    ? capMatched.filter(
        (worker) =>
          isExecutorAllowedForRole(worker.role, executor) &&
          worker.allowedExecutors.includes(executor),
      )
    : capMatched;
  if (eligible.length === 0) {
    return { recommended: null, reason: "executor_not_allowed" };
  }
  if (executor && input.executorCoveredByPlan === false) {
    return { recommended: null, reason: "plan_not_approved" };
  }
  const sorted = [...eligible].sort((a, b) => a.nodeId.localeCompare(b.nodeId));
  return { recommended: sorted[0] ?? null, reason: "matched" };
}
