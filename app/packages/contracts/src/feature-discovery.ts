import { z } from "zod";

export const FEATURE_STATUS_SCHEMA = 1;
export const DEVICE_DISCOVERY_SCHEMA = 1;

export const FeatureSettingSourceSchema = z.enum(["default", "settings", "environment"]);
export type FeatureSettingSource = z.infer<typeof FeatureSettingSourceSchema>;

export const FeatureSettingReasonSchema = z.enum([
  "disabled",
  "class_b_off",
  "lsp_off",
  "missing_runtime",
  "unsupported_platform",
  "release_prerequisite_unmet",
]);
export type FeatureSettingReason = z.infer<typeof FeatureSettingReasonSchema>;

export const FeatureSettingStatusSchema = z.object({
  requested: z.boolean(),
  effective: z.boolean(),
  source: FeatureSettingSourceSchema,
  reason: FeatureSettingReasonSchema.nullable(),
});
export type FeatureSettingStatus = z.infer<typeof FeatureSettingStatusSchema>;

export const FeatureStatusResponseSchema = z.object({
  schema: z.literal(FEATURE_STATUS_SCHEMA),
  lspDirectDownload: FeatureSettingStatusSchema,
  claudeForceLivePreflight: FeatureSettingStatusSchema,
  claudeSubscriptionVerificationRequired: z.boolean(),
});
export type FeatureStatusResponse = z.infer<typeof FeatureStatusResponseSchema>;

export const LspInstallModeSchema = z.enum(["direct", "manual", "unsupported", "disabled"]);
export type LspInstallMode = z.infer<typeof LspInstallModeSchema>;

export const LspUnavailableCodeSchema = z.enum([
  "unsupported_platform",
  "disabled",
  "class_b_off",
  "lsp_off",
  "missing_runtime",
  "not_installed",
  "incompatible",
  "network_download_not_configured",
]);
export type LspUnavailableCode = z.infer<typeof LspUnavailableCodeSchema>;

export const LspServerAvailabilitySchema = z.object({
  platformSupported: z.boolean(),
  queryAvailable: z.boolean(),
  directDownloadEnabled: z.boolean(),
  installMode: LspInstallModeSchema,
  unavailableCode: LspUnavailableCodeSchema.nullable(),
});
export type LspServerAvailability = z.infer<typeof LspServerAvailabilitySchema>;

export const DeviceQueryKindSchema = z.enum(["calendar_busy", "contact_selected"]);
export type DeviceQueryKind = z.infer<typeof DeviceQueryKindSchema>;

const deviceQueryTarget = {
  deviceId: z.string().min(1),
  botId: z.string().min(1),
  conversationId: z.string().min(1),
};

export const DeviceDiscoveryRequestSchema = z.strictObject({
  deviceId: z.string().min(1),
  botId: z.string().min(1),
  conversationId: z.string().min(1),
});
export type DeviceDiscoveryRequest = z.infer<typeof DeviceDiscoveryRequestSchema>;

export const DeviceDiscoveryResponseSchema = z.object({
  schema: z.literal(DEVICE_DISCOVERY_SCHEMA),
  deviceId: z.string().min(1),
  online: z.boolean(),
  supportedKinds: z.array(DeviceQueryKindSchema),
  allowedKinds: z.array(DeviceQueryKindSchema),
  availableKinds: z.array(DeviceQueryKindSchema),
  presenceExpiresInMs: z.number().int().nonnegative(),
});
export type DeviceDiscoveryResponse = z.infer<typeof DeviceDiscoveryResponseSchema>;

export const DevicePermissionRequestSchema = z.strictObject({
  ...deviceQueryTarget,
  queryKind: DeviceQueryKindSchema,
  allow: z.boolean(),
});
export type DevicePermissionRequest = z.infer<typeof DevicePermissionRequestSchema>;

export const DevicePermissionResponseSchema = z.object({
  allowed: z.boolean(),
  deviceId: z.string().min(1),
  queryKind: DeviceQueryKindSchema,
  permissionVersion: z.number().int().nonnegative(),
});
export type DevicePermissionResponse = z.infer<typeof DevicePermissionResponseSchema>;

export const DeviceContactFieldSchema = z.enum(["displayName", "phone", "email", "organization"]);
export type DeviceContactField = z.infer<typeof DeviceContactFieldSchema>;

export const DEVICE_QUERY_MAX_TIMEOUT_MS = 30_000;

const deviceQueryCall = {
  ...deviceQueryTarget,
  requestId: z.string().min(1),
  timeoutMs: z.number().int().min(50).max(DEVICE_QUERY_MAX_TIMEOUT_MS),
};

export const DeviceQueryRequestSchema = z.discriminatedUnion("queryKind", [
  z.strictObject({
    ...deviceQueryCall,
    queryKind: z.literal("calendar_busy"),
    scope: z.strictObject({
      timeZone: z.string().min(1),
      start: z.iso.datetime({ offset: true }),
      end: z.iso.datetime({ offset: true }),
    }),
  }),
  z.strictObject({
    ...deviceQueryCall,
    queryKind: z.literal("contact_selected"),
    scope: z.strictObject({ allowedFields: z.array(DeviceContactFieldSchema).min(1).max(4) }),
  }),
]);
export type DeviceQueryRequest = z.infer<typeof DeviceQueryRequestSchema>;

const deviceQueryAnswer = {
  ...deviceQueryTarget,
  status: z.literal("accepted"),
  requestId: z.string().min(1),
  permissionVersion: z.number().int().nonnegative(),
  observedAt: z.iso.datetime({ offset: true }),
};

const deviceCalendarAnswer = z.object({
  timeZone: z.string().min(1),
  busy: z.array(
    z.object({
      start: z.iso.datetime({ offset: true }),
      end: z.iso.datetime({ offset: true }),
    }),
  ),
});

const deviceContactAnswer = z.object({
  contact: z.partialRecord(DeviceContactFieldSchema, z.string().min(1)),
});

export const DeviceQueryResponseSchema = z.discriminatedUnion("queryKind", [
  z.object({
    ...deviceQueryAnswer,
    queryKind: z.literal("calendar_busy"),
    result: deviceCalendarAnswer,
  }),
  z.object({
    ...deviceQueryAnswer,
    queryKind: z.literal("contact_selected"),
    result: deviceContactAnswer,
  }),
]);
export type DeviceQueryResponse = z.infer<typeof DeviceQueryResponseSchema>;

const deviceInsertCall = {
  ...deviceQueryTarget,
  requestId: z.string().min(1),
  permissionVersion: z.number().int().positive(),
};

export const DeviceInsertRequestSchema = z.discriminatedUnion("queryKind", [
  z.strictObject({
    ...deviceInsertCall,
    queryKind: z.literal("calendar_busy"),
    payload: deviceCalendarAnswer,
  }),
  z.strictObject({
    ...deviceInsertCall,
    queryKind: z.literal("contact_selected"),
    payload: deviceContactAnswer,
  }),
]);
export type DeviceInsertRequest = z.infer<typeof DeviceInsertRequestSchema>;

export const DeviceInsertResponseSchema = z.object({ conversationId: z.string().min(1) });
export type DeviceInsertResponse = z.infer<typeof DeviceInsertResponseSchema>;
