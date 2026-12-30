import {
  AuthStatus,
  DeskEnvironment,
  DeskSessionIdentity,
  type DeviceDiscoveryRequest,
  DeviceDiscoveryRequestSchema,
  type DeviceDiscoveryResponse,
  DeviceDiscoveryResponseSchema,
  type DeviceInsertRequest,
  DeviceInsertRequestSchema,
  type DeviceInsertResponse,
  DeviceInsertResponseSchema,
  type DevicePermissionRequest,
  DevicePermissionRequestSchema,
  type DevicePermissionResponse,
  DevicePermissionResponseSchema,
  type DeviceQueryRequest,
  DeviceQueryRequestSchema,
  type DeviceQueryResponse,
  DeviceQueryResponseSchema,
  type NetworkAddress,
  NetworkStatus,
  passwordProblem,
  RevokeAllDevicesResponse,
  RevokeDeviceResponse,
  SetNetworkPasswordResponse,
  type TailscaleEnableRequest,
  type TailscalePairRequest,
  TailscalePairResponse,
  TailscaleStatus,
} from "@codeden/contracts";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import type { CodeDenClient } from "./client";
import { ApiRequestError, type Fetcher } from "./http";

export interface TailscaleNetworkApi {
  status(): Promise<TailscaleStatus>;
  enable(input?: TailscaleEnableRequest): Promise<TailscaleStatus>;
  disable(): Promise<TailscaleStatus>;
  pair(input?: TailscalePairRequest): Promise<TailscalePairResponse>;
}

/** Network access (§15.1): the switch, the password and signed-in devices. */
export interface NetworkApi {
  status(): Promise<NetworkStatus>;
  /** Turn network access on (needs a password) or off. This computer only. */
  setEnabled(enabled: boolean): Promise<NetworkStatus>;
  /** Set a password, or generate one (returned once). Signs out every remote device. */
  setPassword(
    input: { password: string } | { generate: true },
  ): Promise<SetNetworkPasswordResponse>;
  deletePassword(): Promise<void>;
  signOutDevice(id: string, options?: { isCurrent?: boolean }): Promise<RevokeDeviceResponse>;
  signOutAll(options?: { includesCurrent?: boolean }): Promise<RevokeAllDevicesResponse>;
  discoverDeviceQueries(
    input: DeviceDiscoveryRequest,
    signal?: AbortSignal,
  ): Promise<DeviceDiscoveryResponse>;
  setDeviceQueryPermission(input: DevicePermissionRequest): Promise<DevicePermissionResponse>;
  askDevice(input: DeviceQueryRequest, signal?: AbortSignal): Promise<DeviceQueryResponse>;
  insertDeviceAnswer(input: DeviceInsertRequest): Promise<DeviceInsertResponse>;
  readonly tailscale: TailscaleNetworkApi;
}

export interface AuthApi {
  status(): Promise<AuthStatus>;
}

function revokeCurrentSession(epoch: number) {
  if (epoch === getComposerDraftAuthEpoch()) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
}

export function httpDraftIdentity(origin: string): NonNullable<CodeDenClient["draftIdentity"]> {
  return {
    origin,
    async read(signal, onUnauthorized) {
      const read = async (path: string) => {
        const res = await fetch(`${origin}${path}`, {
          credentials: "include",
          cache: "no-store",
          redirect: "error",
          signal,
        });
        if (res.status === 401) onUnauthorized();
        if (!res.ok) throw new ApiRequestError(res.status, "identity", res.statusText);
        return res.json();
      };
      const readOptionalNetwork = async () => {
        try {
          return NetworkStatus.parse(await read("/api/network"));
        } catch (error) {
          if (error instanceof ApiRequestError && error.status === 403) return null;
          throw error;
        }
      };
      const [environment, session, network] = await Promise.all([
        read("/.well-known/afdesk/environment").then(DeskEnvironment.parse),
        read("/api/auth/status").then((value) => {
          const status = DeskSessionIdentity.parse(value);
          if (status.signedIn === false || status.authenticated === false) {
            onUnauthorized();
            throw new ApiRequestError(401, "unauthorized", "Signed out");
          }
          return status;
        }),
        readOptionalNetwork(),
      ]);
      const remote = session.remote ?? session.mode !== "loopback";
      if (session.mode !== undefined && remote === (session.mode === "loopback")) {
        return null;
      }
      if (!network) {
        return {
          unknown: true,
          instanceId: environment.instanceId,
          fingerprint: JSON.stringify([
            origin,
            environment.environmentId,
            remote,
            session.mode ?? null,
            session.userId ?? null,
            session.accountId ?? null,
            session.deviceId ?? null,
          ]),
        };
      }
      if (remote !== network.remote) {
        return null;
      }
      const current = network.devices.filter((device) => device.current);
      const deviceId = current[0]?.id ?? null;
      if (current.length > 1 || (deviceId === null ? remote : !deviceId.trim())) return null;
      if (session.deviceId !== undefined && session.deviceId !== deviceId) return null;
      return {
        instanceId: environment.instanceId,
        scope: {
          origin,
          hostEnvironmentId: environment.environmentId,
          accountScope:
            session.userId || session.accountId
              ? JSON.stringify([session.userId, session.accountId])
              : null,
          deviceId,
        },
      };
    },
  };
}

export function httpNetworkApi(http: Fetcher): NetworkApi {
  const parse = (v: unknown) => NetworkStatus.parse(v);
  const parseTailscale = (v: unknown) => TailscaleStatus.parse(v);
  return {
    status: () => http.get("/network", parse),
    discoverDeviceQueries: (input, signal) =>
      http.post(
        "/personal-connections/device/discovery",
        DeviceDiscoveryRequestSchema.parse(input),
        DeviceDiscoveryResponseSchema.parse,
        signal ? { signal } : {},
      ),
    setDeviceQueryPermission: (input) =>
      http.call(
        "PUT",
        "/personal-connections/device-permission",
        DevicePermissionRequestSchema.parse(input),
        (v) => DevicePermissionResponseSchema.parse(v),
      ),
    askDevice: (input, signal) =>
      http.post(
        "/personal-connections/device/query",
        DeviceQueryRequestSchema.parse(input),
        (v) => DeviceQueryResponseSchema.parse(v),
        signal ? { signal } : {},
      ),
    insertDeviceAnswer: (input) =>
      http.post(
        "/personal-connections/device/insert",
        DeviceInsertRequestSchema.parse(input),
        (v) => DeviceInsertResponseSchema.parse(v),
      ),
    setEnabled: (enabled) => http.call("PUT", "/network", { enabled }, parse),
    setPassword: (input) =>
      http.post("/network/password", input, (v) => SetNetworkPasswordResponse.parse(v)),
    deletePassword: async () => {
      await http.raw("DELETE", "/network/password");
    },
    signOutDevice: async (id, options) => {
      const epoch = getComposerDraftAuthEpoch();
      const current = useConnectionStore.getState().draftScope?.deviceId;
      const res = await http.call(
        "DELETE",
        `/network/devices/${encodeURIComponent(id)}`,
        undefined,
        (v) => RevokeDeviceResponse.parse(v),
      );
      if ((current ? current === id : options?.isCurrent) && res.revoked && res.id === id) {
        revokeCurrentSession(epoch);
      }
      return res;
    },
    signOutAll: async (options) => {
      const epoch = getComposerDraftAuthEpoch();
      const current = useConnectionStore.getState().draftScope?.deviceId;
      const res = await http.call("DELETE", "/network/devices", undefined, (v) =>
        RevokeAllDevicesResponse.parse(v),
      );
      if (current || options?.includesCurrent) revokeCurrentSession(epoch);
      return res;
    },
    tailscale: {
      status: () => http.get("/network/tailscale", parseTailscale),
      enable: (input) => http.post("/network/tailscale/enable", input ?? {}, parseTailscale),
      disable: () => http.post("/network/tailscale/disable", {}, parseTailscale),
      pair: (input) =>
        http.post("/network/tailscale/pair", input ?? {}, (v) => TailscalePairResponse.parse(v)),
    },
  };
}

export function httpAuthApi(origin: string): AuthApi {
  const base = `${origin}/api/auth`;
  return {
    async status() {
      const epoch = getComposerDraftAuthEpoch();
      const res = await fetch(`${base}/status`, { credentials: "include" });
      if (res.status === 401) revokeCurrentSession(epoch);
      if (!res.ok) throw new ApiRequestError(res.status, "auth_status", res.statusText);
      const status = AuthStatus.parse(await res.json());
      if (!status.signedIn) revokeCurrentSession(epoch);
      return status;
    },
  };
}

const MOCK_ADDRESSES: NetworkAddress[] = [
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
];

/** In-memory network access for the mock client: one signed-in phone, password not set. */
export function mockNetworkApi(): NetworkApi {
  const now = Date.now();
  let status: NetworkStatus = {
    enabled: false,
    passwordSet: false,
    passwordSetAt: null,
    listening: "loopback",
    port: 4317,
    addresses: MOCK_ADDRESSES.slice(0, 1),
    candidates: MOCK_ADDRESSES,
    devices: [
      {
        id: "dev-phone",
        label: "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) Safari/605.1.15",
        address: "192.168.1.31",
        createdAt: new Date(now - 3 * 86_400_000).toISOString(),
        lastSeenAt: new Date(now - 4 * 60_000).toISOString(),
        expiresAt: new Date(now + 87 * 86_400_000).toISOString(),
        current: false,
      },
    ],
    remote: false,
  };
  let tailscaleStatus: TailscaleStatus = {
    featureEnabled: true,
    state: "disabled",
    enabled: false,
    magicDnsName: null,
    servePort: 443,
    baseUrl: null,
    tsIngressPort: null,
    activePairing: null,
    pairedDeviceCount: 0,
    lastError: null,
  };
  let pairSeq = 0;
  const syncTailscaleCount = () => {
    const count = status.devices.filter((d) => d.address === "tailscale-serve").length;
    tailscaleStatus = {
      ...tailscaleStatus,
      pairedDeviceCount: count,
      state:
        tailscaleStatus.enabled && tailscaleStatus.state !== "pairing_open"
          ? count > 0
            ? "paired_active"
            : "serve_ready"
          : tailscaleStatus.state,
    };
  };
  const set = (patch: Partial<NetworkStatus>) => {
    status = { ...status, ...patch };
    status.addresses = status.enabled ? MOCK_ADDRESSES : MOCK_ADDRESSES.slice(0, 1);
    status.listening = status.enabled ? "network" : "loopback";
    syncTailscaleCount();
    return structuredClone(status);
  };
  const words = ["maple", "river", "quiet", "orbit", "candle", "lantern", "harbor", "violet"];
  return {
    status: async () => structuredClone(status),
    async discoverDeviceQueries(input) {
      const parsed = DeviceDiscoveryRequestSchema.parse(input);
      return DeviceDiscoveryResponseSchema.parse({
        schema: 1,
        deviceId: parsed.deviceId,
        online: false,
        supportedKinds: [],
        allowedKinds: [],
        availableKinds: [],
        presenceExpiresInMs: 0,
      });
    },
    async setDeviceQueryPermission(input) {
      const parsed = DevicePermissionRequestSchema.parse(input);
      return DevicePermissionResponseSchema.parse({
        allowed: parsed.allow,
        deviceId: parsed.deviceId,
        queryKind: parsed.queryKind,
        permissionVersion: 1,
      });
    },
    async askDevice(input) {
      DeviceQueryRequestSchema.parse(input);
      throw new ApiRequestError(503, "source_unavailable", "Selected device is offline");
    },
    async insertDeviceAnswer(input) {
      DeviceInsertRequestSchema.parse(input);
      throw new ApiRequestError(409, "permission_changed", "No answer to insert");
    },
    async setEnabled(enabled) {
      if (enabled && !status.passwordSet) {
        throw new ApiRequestError(400, "password_required", "Set a password first.");
      }
      return set({ enabled });
    },
    async setPassword(input) {
      const generated =
        "generate" in input
          ? Array.from({ length: 5 }, () => words[Math.floor(Math.random() * words.length)]).join(
              "-",
            )
          : null;
      const problem = generated ? null : passwordProblem((input as { password: string }).password);
      if (problem) throw new ApiRequestError(400, "weak_password", problem);
      const next = set({ passwordSet: true, passwordSetAt: new Date().toISOString(), devices: [] });
      return { status: next, generated };
    },
    async deletePassword() {
      set({ passwordSet: false, passwordSetAt: null });
    },
    signOutDevice: async (id, options) => {
      const existed = status.devices.some((d) => d.id === id);
      set({ devices: status.devices.filter((d) => d.id !== id) });
      const res = { ok: true as const, revoked: existed, id };
      if (options?.isCurrent && res.ok && res.revoked && res.id === id) {
        useConnectionStore.getState().setAuth("unauthorized");
      }
      return res;
    },
    signOutAll: async (options) => {
      set({ devices: [] });
      const res = { ok: true as const };
      if (options?.includesCurrent && res.ok) {
        useConnectionStore.getState().setAuth("unauthorized");
      }
      return res;
    },
    tailscale: {
      status: async () => {
        syncTailscaleCount();
        return structuredClone(tailscaleStatus);
      },
      enable: async (input) => {
        const servePort = input?.servePort ?? 443;
        const magicDnsName = "agentflow.tailnet.ts.net";
        const baseUrl =
          servePort === 443 ? `https://${magicDnsName}` : `https://${magicDnsName}:${servePort}`;
        const count = status.devices.filter((d) => d.address === "tailscale-serve").length;
        tailscaleStatus = {
          ...tailscaleStatus,
          enabled: true,
          state: count > 0 ? "paired_active" : "serve_ready",
          magicDnsName,
          servePort,
          baseUrl,
          tsIngressPort: 4319,
          pairedDeviceCount: count,
          lastError: null,
        };
        return structuredClone(tailscaleStatus);
      },
      disable: async () => {
        tailscaleStatus = {
          ...tailscaleStatus,
          enabled: false,
          state: "disabled",
          magicDnsName: null,
          baseUrl: null,
          tsIngressPort: null,
          activePairing: null,
          lastError: null,
        };
        return structuredClone(tailscaleStatus);
      },
      pair: async (input) => {
        const host = tailscaleStatus.magicDnsName;
        const baseUrl = tailscaleStatus.baseUrl;
        if (!tailscaleStatus.enabled || !host || !baseUrl) {
          throw new ApiRequestError(
            409,
            "tailscale_not_enabled",
            "Enable Tailscale mobile ingress before creating a pairing code.",
          );
        }
        pairSeq += 1;
        const scope = input?.scope ?? "mobile:standard";
        const code = `afp_mock_pair_${pairSeq}`;
        const pairId = `pair-${pairSeq}`;
        const expiresAt = new Date(Date.now() + 300_000).toISOString();
        const params = new URLSearchParams({
          url: baseUrl,
          code,
          env: "mock-host-id",
          scope,
        });
        const pairParams = new URLSearchParams({
          host: baseUrl,
          code,
          env: "mock-host-id",
          version: "0.1.0",
          scope,
        });
        tailscaleStatus = {
          ...tailscaleStatus,
          state: "pairing_open",
          activePairing: { pairId, scope, expiresAt },
        };
        return {
          pairId,
          code,
          qrUri: `afdesk-pair://v1?${params.toString()}`,
          pairUri: `agentflow://pair?${pairParams.toString()}`,
          scope,
          host,
          expiresAt,
          ...(scope === "qa:node" ? { nodeId: `qa-node-${pairSeq}` } : {}),
        };
      },
    },
  };
}

/** The mock is always this computer, signed in. */
export function mockAuthApi(): AuthApi {
  return {
    status: async () => ({ remote: false, signedIn: true, networkEnabled: false }),
  };
}
