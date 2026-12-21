import { describe, expect, it } from "vitest";
import {
  DEVICE_DISCOVERY_SCHEMA,
  type DeviceDiscoveryRequest,
  DeviceDiscoveryRequestSchema,
  type DeviceDiscoveryResponse,
  DeviceDiscoveryResponseSchema,
  DeviceQueryKindSchema,
  FEATURE_STATUS_SCHEMA,
  FeatureSettingReasonSchema,
  FeatureSettingSourceSchema,
  type FeatureStatusResponse,
  FeatureStatusResponseSchema,
  LspInstallModeSchema,
  type LspServerAvailability,
  LspServerAvailabilitySchema,
  LspUnavailableCodeSchema,
} from "../src";

describe("feature discovery contracts (§50)", () => {
  it("matches FeatureSettingSource closed enum and rejects unknown values", () => {
    expect(FeatureSettingSourceSchema.options).toEqual(["default", "settings", "environment"]);
    for (const value of FeatureSettingSourceSchema.options) {
      expect(FeatureSettingSourceSchema.parse(value)).toBe(value);
    }
    for (const invalid of ["env", "cli", "DEFAULT", ""]) {
      expect(FeatureSettingSourceSchema.safeParse(invalid).success).toBe(false);
    }
  });

  it("matches FeatureSettingReason 6 closed values and rejects unknown values", () => {
    expect(FeatureSettingReasonSchema.options).toEqual([
      "disabled",
      "class_b_off",
      "lsp_off",
      "missing_runtime",
      "unsupported_platform",
      "release_prerequisite_unmet",
    ]);
    for (const value of FeatureSettingReasonSchema.options) {
      expect(FeatureSettingReasonSchema.parse(value)).toBe(value);
    }
    for (const invalid of ["not_built", "missing_dependency", "unknown", ""]) {
      expect(FeatureSettingReasonSchema.safeParse(invalid).success).toBe(false);
    }
  });

  it("round-trips FeatureStatusResponse wire shape and rejects invalid schema or enums", () => {
    const wire: FeatureStatusResponse = {
      schema: FEATURE_STATUS_SCHEMA,
      lspDirectDownload: {
        requested: false,
        effective: false,
        source: "default",
        reason: "disabled",
      },
      claudeForceLivePreflight: {
        requested: false,
        effective: false,
        source: "default",
        reason: null,
      },
      claudeSubscriptionVerificationRequired: true,
    };
    const parsed = FeatureStatusResponseSchema.parse(JSON.parse(JSON.stringify(wire)));
    expect(parsed).toEqual(wire);

    expect(FeatureStatusResponseSchema.safeParse({ ...wire, schema: 2 }).success).toBe(false);
    expect(FeatureStatusResponseSchema.safeParse({ ...wire, schema: "1" }).success).toBe(false);
    expect(
      FeatureStatusResponseSchema.safeParse({
        ...wire,
        lspDirectDownload: { ...wire.lspDirectDownload, reason: "invented_reason" },
      }).success,
    ).toBe(false);
    expect(
      FeatureStatusResponseSchema.safeParse({
        ...wire,
        lspDirectDownload: { ...wire.lspDirectDownload, source: "override" },
      }).success,
    ).toBe(false);
  });

  it("matches LspInstallMode and LspUnavailableCode closed enums and rejects unknown values", () => {
    expect(LspInstallModeSchema.options).toEqual(["direct", "manual", "unsupported", "disabled"]);
    for (const invalid of ["auto", "offline", "DIRECT", ""]) {
      expect(LspInstallModeSchema.safeParse(invalid).success).toBe(false);
    }

    expect(LspUnavailableCodeSchema.options).toEqual([
      "unsupported_platform",
      "disabled",
      "class_b_off",
      "lsp_off",
      "missing_runtime",
      "not_installed",
      "incompatible",
      "network_download_not_configured",
    ]);
    for (const invalid of ["not_built", "release_prerequisite_unmet", "unknown", ""]) {
      expect(LspUnavailableCodeSchema.safeParse(invalid).success).toBe(false);
    }
  });

  it("round-trips LspServerAvailability wire shapes and rejects invalid keys or codes", () => {
    const blocked: LspServerAvailability = {
      platformSupported: true,
      queryAvailable: false,
      directDownloadEnabled: false,
      installMode: "manual",
      unavailableCode: "network_download_not_configured",
    };
    expect(LspServerAvailabilitySchema.parse(JSON.parse(JSON.stringify(blocked)))).toEqual(blocked);

    const ready: LspServerAvailability = {
      platformSupported: true,
      queryAvailable: true,
      directDownloadEnabled: true,
      installMode: "direct",
      unavailableCode: null,
    };
    expect(LspServerAvailabilitySchema.parse(JSON.parse(JSON.stringify(ready)))).toEqual(ready);

    expect(
      LspServerAvailabilitySchema.safeParse({ ...blocked, unavailableCode: "unexpected_code" })
        .success,
    ).toBe(false);
    expect(
      LspServerAvailabilitySchema.safeParse({
        platform_supported: true,
        query_available: true,
        direct_download_enabled: false,
        install_mode: "manual",
        unavailable_code: null,
      }).success,
    ).toBe(false);
  });

  it("matches DeviceQueryKind closed enum and rejects unknown values", () => {
    expect(DeviceQueryKindSchema.options).toEqual(["calendar_busy", "contact_selected"]);
    for (const invalid of ["calendar", "contacts", "calendarBusy", "location_live", ""]) {
      expect(DeviceQueryKindSchema.safeParse(invalid).success).toBe(false);
    }
  });

  it("validates DeviceDiscoveryRequest strictly and rejects unknown or empty fields", () => {
    const request: DeviceDiscoveryRequest = {
      deviceId: "paired-device-id",
      botId: "bot-id",
      conversationId: "private-conversation-id",
    };
    expect(DeviceDiscoveryRequestSchema.parse(JSON.parse(JSON.stringify(request)))).toEqual(
      request,
    );

    for (const forbiddenKey of ["allow", "scope", "requestId", "queryKind", "device_id"]) {
      expect(
        DeviceDiscoveryRequestSchema.safeParse({
          ...request,
          [forbiddenKey]: "unexpected",
        }).success,
      ).toBe(false);
    }

    expect(
      DeviceDiscoveryRequestSchema.safeParse({
        deviceId: "paired-device-id",
        botId: "bot-id",
      }).success,
    ).toBe(false);
    expect(DeviceDiscoveryRequestSchema.safeParse({ ...request, deviceId: "" }).success).toBe(
      false,
    );
    expect(DeviceDiscoveryRequestSchema.safeParse({ ...request, botId: "" }).success).toBe(false);
    expect(DeviceDiscoveryRequestSchema.safeParse({ ...request, conversationId: "" }).success).toBe(
      false,
    );
  });

  it("round-trips online and offline DeviceDiscoveryResponse and rejects invalid fields", () => {
    const online: DeviceDiscoveryResponse = {
      schema: DEVICE_DISCOVERY_SCHEMA,
      deviceId: "paired-device-id",
      online: true,
      supportedKinds: ["calendar_busy", "contact_selected"],
      allowedKinds: ["calendar_busy"],
      availableKinds: ["calendar_busy"],
      presenceExpiresInMs: 42_000,
    };
    expect(DeviceDiscoveryResponseSchema.parse(JSON.parse(JSON.stringify(online)))).toEqual(online);

    const offline: DeviceDiscoveryResponse = {
      schema: DEVICE_DISCOVERY_SCHEMA,
      deviceId: "paired-device-id",
      online: false,
      supportedKinds: [],
      allowedKinds: ["calendar_busy"],
      availableKinds: [],
      presenceExpiresInMs: 0,
    };
    expect(DeviceDiscoveryResponseSchema.parse(JSON.parse(JSON.stringify(offline)))).toEqual(
      offline,
    );

    expect(DeviceDiscoveryResponseSchema.safeParse({ ...online, schema: 2 }).success).toBe(false);
    expect(
      DeviceDiscoveryResponseSchema.safeParse({
        ...online,
        supportedKinds: ["calendar_busy", "location_live"],
      }).success,
    ).toBe(false);
    expect(
      DeviceDiscoveryResponseSchema.safeParse({
        ...offline,
        online: "true",
        presenceExpiresInMs: "0",
      }).success,
    ).toBe(false);
    expect(
      DeviceDiscoveryResponseSchema.safeParse({
        ...offline,
        presenceExpiresInMs: -1,
      }).success,
    ).toBe(false);
    expect(
      DeviceDiscoveryResponseSchema.safeParse({
        ...offline,
        presenceExpiresInMs: 1.5,
      }).success,
    ).toBe(false);
  });
});
