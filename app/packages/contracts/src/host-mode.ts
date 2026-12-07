import { z } from "zod";

/** Operating mode of a headless host managed by the boot guard (§7.4). */
export const HostMode = z.enum(["normal", "boot-hold", "quarantine", "adopting"]);
export type HostMode = z.infer<typeof HostMode>;

/** `GET /api/host/status` response. */
export const HostStatusResponse = z.object({
  mode: HostMode,
  headlessHost: z.boolean(),
  canResume: z.boolean(),
  instanceId: z.string().min(1),
  reason: z.string().optional(),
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
