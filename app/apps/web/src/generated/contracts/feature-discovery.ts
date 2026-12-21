export type DeviceDiscoveryRequest = { deviceId: string, botId: string, conversationId: string, };

export type DeviceDiscoveryResponse = { schema: number, deviceId: string, online: boolean, supportedKinds: Array<DeviceQueryKind>, allowedKinds: Array<DeviceQueryKind>, availableKinds: Array<DeviceQueryKind>, presenceExpiresInMs: number, };

export type DeviceQueryKind = "calendar_busy" | "contact_selected";

export type FeatureSettingReason = "disabled" | "class_b_off" | "lsp_off" | "missing_runtime" | "unsupported_platform" | "release_prerequisite_unmet";

export type FeatureSettingSource = "default" | "settings" | "environment";

export type FeatureSettingStatus = { requested: boolean, effective: boolean, source: FeatureSettingSource, reason: FeatureSettingReason | null, };

export type FeatureStatusResponse = { schema: number, lspDirectDownload: FeatureSettingStatus, claudeForceLivePreflight: FeatureSettingStatus, claudeSubscriptionVerificationRequired: boolean, };

export type LspInstallMode = "direct" | "manual" | "unsupported" | "disabled";

export type LspServerAvailability = { platformSupported: boolean, queryAvailable: boolean, directDownloadEnabled: boolean, installMode: LspInstallMode, unavailableCode: LspUnavailableCode | null, };

export type LspUnavailableCode = "unsupported_platform" | "disabled" | "class_b_off" | "lsp_off" | "missing_runtime" | "not_installed" | "incompatible" | "network_download_not_configured";
