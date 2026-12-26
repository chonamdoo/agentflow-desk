import { z } from "zod";

/** Operating mode of a headless host managed by the boot guard (§7.4). */
export const HostMode = z.enum(["normal", "boot-hold", "quarantine", "adopting"]);
export type HostMode = z.infer<typeof HostMode>;

export const HostPressureKind = z.enum(["cpu", "memory", "disk"]);
export type HostPressureKind = z.infer<typeof HostPressureKind>;

export const HostServerSource = z.enum(["project", "agent", "host"]);
export type HostServerSource = z.infer<typeof HostServerSource>;

export const HostResourcesSnapshot = z.object({
  hostName: z.string().nullable(),
  cpuCores: z.number().int().nonnegative(),
  loadAvg1m: z.number().nullable(),
  cpuBusyRatio: z.number().min(0).max(1).nullable(),
  overloaded: z.boolean(),
  pressureKind: HostPressureKind.nullable(),
  memoryTotalBytes: z.number().int().nonnegative().nullable(),
  memoryUsedBytes: z.number().int().nonnegative().nullable(),
  diskTotalBytes: z.number().int().nonnegative().nullable(),
  diskFreeBytes: z.number().int().nonnegative().nullable(),
  diskLow: z.boolean(),
  waitingTasksCount: z.number().int().nonnegative(),
  sampledAt: z.string().min(1),
});
export type HostResourcesSnapshot = z.infer<typeof HostResourcesSnapshot>;

export const HostLocalServer = z.object({
  port: z.number().int().min(1).max(65535),
  host: z.string().min(1),
  url: z.string().min(1),
  label: z.string(),
  source: HostServerSource,
  projectId: z.string().min(1).optional(),
});
export type HostLocalServer = z.infer<typeof HostLocalServer>;

export const HostResourcesChangedPayload = z.object({
  hostResources: HostResourcesSnapshot,
  servers: z.array(HostLocalServer).optional(),
});
export type HostResourcesChangedPayload = z.infer<typeof HostResourcesChangedPayload>;

/** `GET /api/host/status` response. */
export const HostStatusResponse = z.object({
  mode: HostMode,
  headlessHost: z.boolean(),
  canResume: z.boolean(),
  instanceId: z.string().min(1),
  reason: z.string().optional(),
  hostResources: HostResourcesSnapshot.optional(),
  servers: z.array(HostLocalServer).optional(),
});
export type HostStatusResponse = z.infer<typeof HostStatusResponse>;

/** `POST /api/host/resume` response when transitioning from `boot-hold` to `normal`. */
export const HostResumeResponse = z.object({
  ok: z.literal(true),
  mode: z.literal("normal"),
  restarting: z.literal(true),
});
export type HostResumeResponse = z.infer<typeof HostResumeResponse>;

/** Payload of the `host.mode_changed` domain event broadcast over `/ws`. */
export const HostModeChangedPayload = z.object({
  mode: HostMode,
  instanceId: z.string().min(1),
});
export type HostModeChangedPayload = z.infer<typeof HostModeChangedPayload>;
