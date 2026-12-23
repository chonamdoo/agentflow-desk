import { describe, expect, it } from "vitest";
import {
  AuthStatus,
  classifyRemoteDevice,
  DeviceExchangeRequest,
  DeviceExchangeResponse,
  DeviceIssueRequest,
  DeviceIssueResponse,
  IngressKind,
  MobileScope,
  NetworkStatus,
  PASSWORD_MIN_LENGTH,
  passwordProblem,
  RemoteAccessFile,
  RemoteDevice,
  RemoteSessionRecord,
  RevokeAllDevicesResponse,
  RevokeDeviceResponse,
  SetNetworkAccessRequest,
  SetNetworkPasswordRequest,
  SetNetworkPasswordResponse,
  TailscalePairRequest,
  TailscaleStatus,
} from "../src";

const roundTrip = <T>(schema: { parse: (v: unknown) => T }, value: T) =>
  expect(schema.parse(JSON.parse(JSON.stringify(value)))).toEqual(value);

const status: NetworkStatus = {
  enabled: true,
  passwordSet: true,
  passwordSetAt: "2026-11-08T09:00:00.000Z",
  listening: "network",
  port: 4317,
  addresses: [
    {
      kind: "local",
      label: "This computer",
      interfaceName: null,
      host: "localhost",
      url: "http://localhost:4317",
    },
    {
      kind: "lan",
      label: "Wi-Fi",
      interfaceName: "Wi-Fi",
      host: "192.168.1.20",
      url: "http://192.168.1.20:4317",
    },
    {
      kind: "vpn",
      label: "Tailscale",
      interfaceName: "Tailscale",
      host: "100.101.102.103",
      url: "http://100.101.102.103:4317",
    },
  ],
  candidates: [],
  devices: [
    {
      id: "d1",
      label: "Mozilla/5.0 (iPhone)",
      address: "192.168.1.30",
      createdAt: "2026-11-08T09:00:00.000Z",
      lastSeenAt: "2026-11-08T09:10:00.000Z",
      expiresAt: "2027-02-06T09:00:00.000Z",
      current: false,
    },
  ],
  remote: false,
};

describe("network access contracts", () => {
  it("round-trips the status and request shapes", () => {
    roundTrip(NetworkStatus, status);
    roundTrip(SetNetworkPasswordResponse, { status, generated: "maple-river-quiet-orbit-candle" });
    roundTrip(SetNetworkPasswordResponse, { status, generated: null });
    roundTrip(SetNetworkPasswordRequest, { password: "a long enough password" });
    roundTrip(SetNetworkPasswordRequest, { generate: true });
    roundTrip(SetNetworkAccessRequest, { enabled: false });
    roundTrip(AuthStatus, { remote: true, signedIn: false, networkEnabled: true });
  });

  it("rejects bad requests", () => {
    expect(SetNetworkPasswordRequest.safeParse({}).success).toBe(false);
    expect(SetNetworkPasswordRequest.safeParse({ generate: false }).success).toBe(false);
    expect(SetNetworkAccessRequest.safeParse({ enabled: "yes" }).success).toBe(false);
    expect(NetworkStatus.safeParse({ ...status, listening: "everywhere" }).success).toBe(false);
  });

  it("parses live 1178bb682 GET /api/network wire shapes without fabricating fields", () => {
    const loopbackWire = {
      enabled: false,
      port: 4318,
      hasPassword: false,
      devices: [],
      listening: "loopback",
      addresses: [
        {
          kind: "local",
          label: "이 컴퓨터",
          interfaceName: null,
          host: "127.0.0.1",
          url: "http://127.0.0.1:4318",
        },
      ],
      candidates: [
        {
          kind: "local",
          label: "이 컴퓨터",
          interfaceName: null,
          host: "127.0.0.1",
          url: "http://127.0.0.1:4318",
        },
      ],
      remote: false,
    };
    expect(NetworkStatus.parse(loopbackWire)).toEqual({
      enabled: false,
      passwordSet: false,
      passwordSetAt: null,
      listening: "loopback",
      port: 4318,
      addresses: loopbackWire.addresses,
      candidates: loopbackWire.candidates,
      devices: [],
      remote: false,
    });

    const pairedMobileDevice = RemoteDevice.parse({
      id: "mob-1",
      label: "iPhone 16",
      platform: "ios",
      scope: "mobile:standard",
      boundHost: "https://desk.tailnet.ts.net",
      createdAt: "2026-12-13T10:00:00.000Z",
      last_seen_at: "2026-12-13T10:05:00.000Z",
      expiresAt: "2027-01-12T10:00:00.000Z",
      is_current: true,
    });
    expect(pairedMobileDevice).toEqual({
      id: "mob-1",
      label: "iPhone 16",
      address: null,
      boundHost: "https://desk.tailnet.ts.net",
      scope: "mobile:standard",
      platform: "ios",
      createdAt: "2026-12-13T10:00:00.000Z",
      lastSeenAt: "2026-12-13T10:05:00.000Z",
      expiresAt: "2027-01-12T10:00:00.000Z",
      current: true,
    });

    const sshAttachDevice = RemoteDevice.parse({
      id: "attach-1",
      label: "MacBook Pro",
      scope: "desktop:attach",
      boundHost: "http://127.0.0.1:54321",
      createdAt: "2026-12-13T11:00:00.000Z",
      expiresAt: "2026-12-13T23:00:00.000Z",
      current: false,
      is_current: false,
    });
    expect(sshAttachDevice).toEqual({
      id: "attach-1",
      label: "MacBook Pro",
      address: null,
      boundHost: "http://127.0.0.1:54321",
      scope: "desktop:attach",
      createdAt: "2026-12-13T11:00:00.000Z",
      lastSeenAt: null,
      expiresAt: "2026-12-13T23:00:00.000Z",
      current: false,
    });
    expect(classifyRemoteDevice(sshAttachDevice)).toBe("ssh-attach");

    const nullOptionalsDevice = RemoteDevice.parse({
      id: "mob-null-opt",
      label: "Paired Without Platform",
      platform: null,
      scope: "mobile:standard",
      boundHost: null,
      createdAt: "2026-12-13T12:00:00.000Z",
      last_seen_at: "2026-12-13T12:01:00.000Z",
      expiresAt: "2027-01-12T12:00:00.000Z",
      is_current: false,
    });
    expect(nullOptionalsDevice).toEqual({
      id: "mob-null-opt",
      label: "Paired Without Platform",
      address: null,
      boundHost: undefined,
      scope: "mobile:standard",
      platform: undefined,
      createdAt: "2026-12-13T12:00:00.000Z",
      lastSeenAt: "2026-12-13T12:01:00.000Z",
      expiresAt: "2027-01-12T12:00:00.000Z",
      current: false,
    });
    expect(classifyRemoteDevice(nullOptionalsDevice)).toBe("mobile");

    const nullScopeDevice = RemoteDevice.parse({
      id: "lan-null-opt",
      label: "Safari on Mac",
      address: "192.168.1.50",
      platform: null,
      scope: null,
      boundHost: null,
      createdAt: "2026-12-13T12:05:00.000Z",
      last_seen_at: null,
      expiresAt: "2027-01-12T12:05:00.000Z",
      is_current: false,
    });
    expect(nullScopeDevice.platform).toBeUndefined();
    expect(nullScopeDevice.scope).toBeUndefined();
    expect(nullScopeDevice.boundHost).toBeUndefined();
    expect(classifyRemoteDevice(nullScopeDevice)).toBe("lan");

    const withDevices = NetworkStatus.parse({
      ...loopbackWire,
      hasPassword: true,
      devices: [
        {
          id: "mob-1",
          label: "iPhone 16",
          platform: null,
          scope: "mobile:standard",
          boundHost: "https://desk.tailnet.ts.net",
          createdAt: "2026-12-13T10:00:00.000Z",
          last_seen_at: "2026-12-13T10:05:00.000Z",
          expiresAt: "2027-01-12T10:00:00.000Z",
          is_current: false,
        },
        {
          id: "attach-1",
          label: "MacBook Pro",
          boundHost: "http://127.0.0.1:54321",
          createdAt: "2026-12-13T11:00:00.000Z",
          expiresAt: "2026-12-13T23:00:00.000Z",
          current: true,
          is_current: true,
        },
        {
          id: "mob-null-opt",
          label: "Loopback Phone",
          platform: null,
          scope: "mobile:standard",
          boundHost: null,
          createdAt: "2026-12-13T12:00:00.000Z",
          last_seen_at: "2026-12-13T12:01:00.000Z",
          expiresAt: "2027-01-12T12:00:00.000Z",
          is_current: false,
        },
      ],
    });
    expect(withDevices.passwordSet).toBe(true);
    expect(withDevices.passwordSetAt).toBeNull();
    expect(withDevices.devices[0]?.address).toBeNull();
    expect(withDevices.devices[0]?.platform).toBeUndefined();
    expect(withDevices.devices[0]?.boundHost).toBe("https://desk.tailnet.ts.net");
    expect(withDevices.devices[1]?.lastSeenAt).toBeNull();
    expect(withDevices.devices[1]?.current).toBe(true);
    expect(withDevices.devices[2]?.platform).toBeUndefined();
    expect(withDevices.devices[2]?.boundHost).toBeUndefined();
    expect(withDevices.devices[2] && classifyRemoteDevice(withDevices.devices[2])).toBe("mobile");

    const tsStatusWithoutActivePairing = TailscaleStatus.parse({
      featureEnabled: true,
      enabled: false,
      available: false,
      ok: false,
      state: "disabled",
      host: null,
      magicDnsName: null,
      dnsName: null,
      baseUrl: null,
      servePort: 443,
      tsIngressPort: null,
      tailscaleIps: [],
      httpsServeEnabled: false,
      pairedDeviceCount: 2,
      lastError: null,
    });
    expect(tsStatusWithoutActivePairing.activePairing).toBeNull();
    expect(tsStatusWithoutActivePairing.pairedDeviceCount).toBe(2);
  });

  it("classifies paired mobile, desktop:attach, and LAN devices distinctly and validates strict revoke responses", () => {
    const mobilePaired = RemoteDevice.parse({
      id: "mob-pair-1",
      label: "iPhone 16 Pro",
      scope: "mobile:standard",
      platform: "ios",
      boundHost: "https://desk.tailnet.ts.net",
      createdAt: "2026-12-13T10:00:00.000Z",
      last_seen_at: "2026-12-13T10:05:00.000Z",
      expiresAt: "2027-01-12T10:00:00.000Z",
      is_current: false,
    });
    const sshAttach = RemoteDevice.parse({
      id: "ssh-1",
      label: "MacBook Pro",
      scope: "desktop:attach",
      boundHost: "http://127.0.0.1:54321",
      createdAt: "2026-12-13T11:00:00.000Z",
      expiresAt: "2026-12-13T23:00:00.000Z",
      is_current: true,
    });
    const lan = RemoteDevice.parse({
      id: "lan-1",
      label: "Workstation",
      address: "192.168.1.44",
      createdAt: "2026-12-13T11:00:00.000Z",
      lastSeenAt: "2026-12-13T11:10:00.000Z",
      expiresAt: "2027-01-12T11:00:00.000Z",
      current: false,
    });
    expect(classifyRemoteDevice(mobilePaired)).toBe("mobile");
    expect(classifyRemoteDevice(sshAttach)).toBe("ssh-attach");
    expect(classifyRemoteDevice(lan)).toBe("lan");

    expect(RevokeDeviceResponse.parse({ ok: true, revoked: true, id: "mob-pair-1" })).toEqual({
      ok: true,
      revoked: true,
      id: "mob-pair-1",
    });
    expect(RevokeDeviceResponse.parse({ ok: true, revoked: false, id: "mob-pair-1" })).toEqual({
      ok: true,
      revoked: false,
      id: "mob-pair-1",
    });
    expect(RevokeAllDevicesResponse.parse({ ok: true })).toEqual({ ok: true });
    expect(() =>
      RevokeDeviceResponse.parse({
        enabled: false,
        passwordSet: false,
        passwordSetAt: null,
        listening: "loopback",
        port: 4318,
        addresses: [],
        candidates: [],
        devices: [],
        remote: false,
      }),
    ).toThrow();
    expect(() => RevokeDeviceResponse.parse({ ok: true, id: "mob-pair-1" })).toThrow();
    expect(() => RevokeAllDevicesResponse.parse({ ok: false })).toThrow();
  });

  it("rejects missing, non-boolean, or conflicting network status and device wire aliases", () => {
    const baseStatusWithoutPassword = {
      enabled: false,
      listening: "loopback",
      port: 4318,
      addresses: [],
      candidates: [],
      devices: [],
      remote: false,
    };
    expect(() => NetworkStatus.parse(baseStatusWithoutPassword)).toThrow();
    expect(() =>
      NetworkStatus.parse({ ...baseStatusWithoutPassword, hasPassword: true, passwordSet: false }),
    ).toThrow();
    expect(() =>
      NetworkStatus.parse({ ...baseStatusWithoutPassword, hasPassword: "true" }),
    ).toThrow();
    expect(() =>
      NetworkStatus.parse({ ...baseStatusWithoutPassword, hasPassword: true, passwordSet: "true" }),
    ).toThrow();
    expect(() =>
      NetworkStatus.parse({
        ...baseStatusWithoutPassword,
        hasPassword: false,
        passwordSetAt: "not-a-timestamp",
      }),
    ).toThrow();

    const baseDeviceWithoutCurrent = {
      id: "d-neg",
      label: "Device",
      createdAt: "2026-12-13T10:00:00.000Z",
      expiresAt: "2027-01-12T10:00:00.000Z",
    };
    expect(() => RemoteDevice.parse(baseDeviceWithoutCurrent)).toThrow();
    expect(() =>
      RemoteDevice.parse({ ...baseDeviceWithoutCurrent, is_current: true, current: false }),
    ).toThrow();
    expect(() => RemoteDevice.parse({ ...baseDeviceWithoutCurrent, is_current: "yes" })).toThrow();
    expect(() =>
      RemoteDevice.parse({
        ...baseDeviceWithoutCurrent,
        is_current: false,
        lastSeenAt: "2026-12-13T10:05:00.000Z",
        last_seen_at: "2026-12-13T10:06:00.000Z",
      }),
    ).toThrow();
    expect(() =>
      RemoteDevice.parse({
        ...baseDeviceWithoutCurrent,
        is_current: false,
        last_seen_at: "not-a-timestamp",
      }),
    ).toThrow();
  });

  it("defaults the persisted file to off with no password and keeps only token hashes", () => {
    expect(RemoteAccessFile.parse({})).toEqual({
      schemaVersion: 1,
      enabled: false,
      password: null,
      sessions: [],
    });
    const file: RemoteAccessFile = {
      schemaVersion: 1,
      enabled: true,
      password: { hash: "scrypt$32768$8$1$c2FsdA$aGFzaA", setAt: "2026-11-08T09:00:00.000Z" },
      sessions: [
        {
          id: "s1",
          tokenHash: "a".repeat(64),
          label: "Safari",
          address: "192.168.1.30",
          createdAt: "2026-11-08T09:00:00.000Z",
          lastSeenAt: "2026-11-08T09:00:00.000Z",
          expiresAt: "2027-02-06T09:00:00.000Z",
        },
      ],
    };
    roundTrip(RemoteAccessFile, file);
    expect(() =>
      RemoteAccessFile.parse({ ...file, password: { hash: "plain", setAt: file.password?.setAt } }),
    ).toThrow();
    expect(() =>
      RemoteAccessFile.parse({ ...file, sessions: [{ ...file.sessions[0], tokenHash: "raw" }] }),
    ).toThrow();
  });
});

describe("passwordProblem", () => {
  it("requires at least 15 characters", () => {
    expect(PASSWORD_MIN_LENGTH).toBe(15);
    expect(passwordProblem("short pass")).toMatch(/at least 15/);
    expect(passwordProblem("fourteen chars")).toMatch(/at least 15/);
    expect(passwordProblem("a".repeat(300))).toMatch(/at most/);
  });

  it("accepts passphrases and long sentences", () => {
    expect(passwordProblem("maple-river-quiet-orbit-candle")).toBeNull();
    expect(passwordProblem("my cat sleeps on the router")).toBeNull();
    expect(passwordProblem("Tr0ub4dor&3-and-more")).toBeNull();
    expect(passwordProblem("839201746518203")).toBeNull();
  });

  it("refuses repeats", () => {
    for (const pw of [
      "aaaaaaaaaaaaaaa",
      "abababababababab",
      "abcabcabcabcabcabc",
      "1111122222111112",
    ]) {
      expect(passwordProblem(pw), pw).toMatch(/repeats/);
    }
  });

  it("refuses sequences, forwards and backwards", () => {
    for (const pw of [
      "abcdefghijklmnop",
      "123456789012345",
      "zyxwvutsrqponmlk",
      "qwertyuiopasdfgh",
      "1qaz2wsx3edc4rfv",
      "9876543210987654",
    ]) {
      expect(passwordProblem(pw), pw).toMatch(/sequence/);
    }
  });

  it("refuses very common passwords padded out", () => {
    for (const pw of [
      "passwordpassword",
      "password1234567",
      "Password!2026!!!",
      "iloveyou iloveyou",
      "correcthorsebatterystaple",
      "correct horse battery staple",
      "letmein-letmein!",
    ]) {
      expect(passwordProblem(pw), pw).not.toBeNull();
    }
  });
});

describe("mobile scopes and ingress kinds", () => {
  it("accepts existing and additive MobileScope values and rejects unknown values", () => {
    for (const scope of ["mobile:standard", "mobile:readonly", "qa:node", "desktop:attach"]) {
      expect(MobileScope.parse(scope)).toBe(scope);
    }
    expect(MobileScope.safeParse("mobile:admin").success).toBe(false);
    expect(MobileScope.safeParse("").success).toBe(false);
  });

  it("allows pairing requests and session records with additive scopes", () => {
    expect(TailscalePairRequest.parse({})).toEqual({ scope: "mobile:standard" });
    roundTrip(TailscalePairRequest, { label: "Mac QA Node", scope: "qa:node" });
    roundTrip(TailscalePairRequest, { scope: "qa:node", projectIds: ["project-1"] });
    expect(TailscalePairRequest.safeParse({ scope: "qa:node", projectIds: [""] }).success).toBe(
      false,
    );
    roundTrip(TailscalePairRequest, { label: "Mac Desktop", scope: "desktop:attach" });
    roundTrip(RemoteSessionRecord, {
      id: "sess-attach-1",
      tokenHash: "b".repeat(64),
      label: "Desktop Attach",
      address: "127.0.0.1",
      createdAt: "2026-11-26T10:00:00.000Z",
      lastSeenAt: "2026-11-26T10:00:00.000Z",
      expiresAt: "2026-11-26T22:00:00.000Z",
      scope: "desktop:attach",
      boundHost: "http://127.0.0.1:54321",
    });
  });

  it("accepts all IngressKind values and rejects unknown ingresses", () => {
    for (const ingress of ["local", "tailscale-remote", "ssh-attach"]) {
      expect(IngressKind.parse(ingress)).toBe(ingress);
    }
    expect(IngressKind.safeParse("lan").success).toBe(false);
    expect(IngressKind.safeParse("public").success).toBe(false);
  });

  it("round-trips desktop:attach device issue and exchange boundary schemas", () => {
    roundTrip(DeviceIssueRequest, { scope: "desktop:attach" });
    roundTrip(DeviceIssueResponse, {
      code: "afd_test_device_code_123456",
      instanceId: "inst-123",
      version: "0.7.8",
      expiresAt: "2026-11-26T10:02:00.000Z",
    });
    roundTrip(DeviceExchangeRequest, {
      code: "afd_test_device_code_123456",
      deviceLabel: "MacBook Pro Desktop",
      instanceId: "inst-123",
    });
    roundTrip(DeviceExchangeResponse, {
      sessionId: "sess-attach-1",
      scope: "desktop:attach",
      boundOrigin: "http://127.0.0.1:54327",
      expiresAt: "2026-11-26T22:00:00.000Z",
      instanceId: "inst-123",
      serverVersion: "0.7.8",
    });

    expect(DeviceIssueRequest.safeParse({ scope: "mobile:standard" }).success).toBe(false);
    expect(DeviceExchangeRequest.safeParse({ code: "" }).success).toBe(false);
    expect(
      DeviceExchangeResponse.safeParse({
        sessionId: "sess-attach-1",
        scope: "mobile:standard",
        boundOrigin: "http://127.0.0.1:54327",
        expiresAt: "2026-11-26T22:00:00.000Z",
        instanceId: "inst-123",
        serverVersion: "0.7.8",
      }).success,
    ).toBe(false);
  });
});
