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
