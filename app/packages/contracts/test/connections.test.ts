import { describe, expect, it } from "vitest";
import {
  ConnectionsCapabilitiesResponseSchema,
  REMOTE_RELAY_CONNECTION_STATES,
} from "../src/connections";

const BASE_CAPABILITIES = {
  channels: [
    {
      id: "gmail",
      canReceive: true,
      canDraft: true,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
  ],
  mcp: {
    scopeModes: ["all_allowed_bots", "selected_bots_only"],
    desktopOnlyInstall: true,
  },
  externalBots: {
    pairingSupported: false,
    optInDefaultOff: true,
    fixedSecurityLocks: ["read_only", "no_tools", "no_host_access"],
    oneClickRevoke: true,
    catalog: [
      { id: "muse_ai", status: "planned" },
      { id: "pickle", status: "planned" },
    ],
  },
};

const CONNECTED_REMOTE_RELAY = {
  enabled: true,
  connected: true,
  state: "connected",
  defaultScope: "mobile:readonly",
  readOnlyDefault: true,
  optInDefaultOff: true,
  requiresVerifiedSession: true,
  activeSessions: 2,
  supportsHostMode: true,
  krOnly: true,
};

describe("ConnectionsCapabilitiesResponseSchema remoteRelay contract", () => {
  it("accepts responses without remoteRelay and with connected, rejected, and reconnecting states", () => {
    expect(ConnectionsCapabilitiesResponseSchema.safeParse(BASE_CAPABILITIES).success).toBe(true);

    const connected = ConnectionsCapabilitiesResponseSchema.safeParse({
      ...BASE_CAPABILITIES,
      remoteRelay: CONNECTED_REMOTE_RELAY,
    });
    expect(connected.success).toBe(true);
    if (connected.success) {
      expect(connected.data.remoteRelay).toEqual(CONNECTED_REMOTE_RELAY);
    }

    const rejected = ConnectionsCapabilitiesResponseSchema.safeParse({
      ...BASE_CAPABILITIES,
      remoteRelay: {
        ...CONNECTED_REMOTE_RELAY,
        connected: false,
        state: "rejected",
        activeSessions: 0,
        lastErrorCode: "unauthorized",
      },
    });
    expect(rejected.success).toBe(true);
    if (rejected.success) {
      expect(rejected.data.remoteRelay?.state).toBe("rejected");
      expect(rejected.data.remoteRelay?.lastErrorCode).toBe("unauthorized");
    }

    const reconnecting = ConnectionsCapabilitiesResponseSchema.safeParse({
      ...BASE_CAPABILITIES,
      remoteRelay: {
        ...CONNECTED_REMOTE_RELAY,
        connected: false,
        state: "reconnecting",
        activeSessions: 0,
        lastErrorCode: "relay_unreachable",
      },
    });
    expect(reconnecting.success).toBe(true);
    if (reconnecting.success) {
      expect(reconnecting.data.remoteRelay?.state).toBe("reconnecting");
      expect(reconnecting.data.remoteRelay?.lastErrorCode).toBe("relay_unreachable");
    }

    for (const state of REMOTE_RELAY_CONNECTION_STATES) {
      expect(
        ConnectionsCapabilitiesResponseSchema.safeParse({
          ...BASE_CAPABILITIES,
          remoteRelay: {
            ...CONNECTED_REMOTE_RELAY,
            state,
          },
        }).success,
      ).toBe(true);
    }
  });

  it("rejects unknown keys, null omitted-only fields, unknown values, and invalid field types", () => {
    const invalidPayloads: unknown[] = [
      { ...BASE_CAPABILITIES, extraKey: true },
      { ...BASE_CAPABILITIES, remoteRelay: null },
      { ...BASE_CAPABILITIES, remoteRelay: { ...CONNECTED_REMOTE_RELAY, extraKey: true } },
      { ...BASE_CAPABILITIES, remoteRelay: { ...CONNECTED_REMOTE_RELAY, state: "unknown" } },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, defaultScope: "mobile:standard" },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, activeSessions: -1 },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, activeSessions: 1.5 },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, activeSessions: "2" },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, enabled: "true" },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, krOnly: 1 },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, lastErrorCode: null },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, lastErrorCode: "" },
      },
      {
        ...BASE_CAPABILITIES,
        remoteRelay: { ...CONNECTED_REMOTE_RELAY, lastErrorCode: 401 },
      },
    ];

    for (const payload of invalidPayloads) {
      expect(ConnectionsCapabilitiesResponseSchema.safeParse(payload).success).toBe(false);
    }
  });
});
