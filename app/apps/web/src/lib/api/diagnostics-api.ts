import { ProviderAccountCapabilities } from "@codeden/contracts";
import { z } from "zod";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { ApiRequestError, capabilityDetails, type Fetcher } from "./http";
import { fetchRawAuthStatus, type RealtimeSessionContext } from "./ws-ticket";

const ActiveEnvWireSchema = z.object({
  provider: z.string(),
  accountId: z.string().nullable(),
  agyHome: z.string().nullable(),
  env: z.record(z.string(), z.string()),
  legacyFallbackUsed: z.boolean(),
});

export interface SafeActiveEnv {
  readonly provider: string;
  readonly accountMatched: boolean;
  readonly isolatedHomeConfigured: boolean;
  readonly environmentEntryCount: number;
  readonly legacyFallbackUsed: boolean;
}

const SkillTransportSchema = z.enum(["host", "stdio", "stdio_config", "sandboxed_stdio"]);
export type SkillTransport = z.infer<typeof SkillTransportSchema>;

const ProviderContractClassSchema = z.enum([
  "official_cli",
  "local_http",
  "external_http",
  "external_bridge",
]);
export type ProviderContractClass = z.infer<typeof ProviderContractClassSchema>;

const ProviderContractSchema = z.object({
  id: z.string(),
  aliases: z.array(z.string()),
  class: ProviderContractClassSchema,
  enabled: z.boolean(),
  disabled: z.boolean(),
  invariantsValid: z.boolean(),
  chatTurnAllowed: z.boolean(),
  supportsChatTurns: z.boolean(),
  readOnlySupported: z.boolean(),
  accountCapabilities: ProviderAccountCapabilities.optional(),
  auth: z.object({
    allowsCliLogin: z.boolean(),
    allowsApiKey: z.boolean(),
    allowsUnauthenticatedLocal: z.boolean(),
    allowsCredentialForwarding: z.boolean(),
    requiresTlsForRemoteCredentials: z.boolean(),
    forbidsTcpOnlyProbe: z.boolean(),
  }),
  modelEffort: z.object({
    supportsReasoningEffort: z.boolean(),
    forbidsImplicitSubstitution: z.boolean(),
  }),
  context: z.object({
    supportsCompactionReporting: z.boolean(),
    supportsResponseStylePresets: z.boolean(),
    unknownUsageDistinctFromZero: z.boolean(),
  }),
  events: z.object({
    supportsTurnStream: z.boolean(),
    forbidsCompletionSpoofing: z.boolean(),
  }),
  checklist: z.object({
    liveTodoStream: z.boolean(),
    checklistIsCompletionTruth: z.boolean(),
  }),
  delegation: z.object({
    afCodingDelegation: z.boolean(),
    liveSubagentStream: z.boolean(),
    parentOwnershipEnforced: z.boolean(),
    childCannotEscalateParent: z.boolean(),
  }),
  cancelRecovery: z.object({
    supportsTurnCancel: z.boolean(),
    supportsIsolatedResume: z.boolean(),
    disabledProviderForbidsResume: z.boolean(),
  }),
  usage: z.object({
    unknownDistinctFromZero: z.boolean(),
    deduplicatesReplayedEvents: z.boolean(),
  }),
  skillDelivery: z.object({
    transport: SkillTransportSchema,
    hostBodyAndEventVerified: z.boolean(),
    supported: z.boolean(),
  }),
});
export type ProviderContract = z.infer<typeof ProviderContractSchema>;

const ProviderContractsResponseSchema = z.object({
  contracts: z.array(ProviderContractSchema),
  knownProviderIds: z.array(z.string()),
  defaultSkillTransport: SkillTransportSchema,
});
export type ProviderContractsResponse = z.infer<typeof ProviderContractsResponseSchema>;

const RunnerStatusEntrySchema = z.object({
  id: z.string(),
  backend: z.string(),
  home: z.boolean(),
  runnerId: z.string().nullable(),
  sandboxRef: z.string().nullable(),
  projectId: z.string().nullable(),
  sessionId: z.string().nullable(),
  state: z.string(),
  version: z.string().nullable(),
  imageVersion: z.string().nullable(),
  createdAt: z.string(),
  lastSeenAt: z.string().nullable(),
  lastError: z.string().nullable(),
});

const RunnerStatusResponseSchema = z.object({
  runners: z.array(RunnerStatusEntrySchema),
});
export type RunnerStatusResponse = z.infer<typeof RunnerStatusResponseSchema>;

export interface ActiveEnvQuery {
  readonly provider?: string;
  readonly accountId?: string;
}

export interface WsTicketProbeResult {
  readonly ok: true;
  readonly expiresInSec: number;
  readonly expiresAt: string;
  readonly latencyMs: number;
}

export interface DiagnosticsApi {
  getActiveEnvSummary(
    query?: ActiveEnvQuery,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<SafeActiveEnv>;
  getProviderContracts(opts?: {
    readonly signal?: AbortSignal;
  }): Promise<ProviderContractsResponse>;
  getRunnerStatus(opts?: { readonly signal?: AbortSignal }): Promise<RunnerStatusResponse>;
  getRealtimeAuthContext(opts?: { readonly signal?: AbortSignal }): Promise<RealtimeSessionContext>;
  probeTicketedWs(opts?: { readonly signal?: AbortSignal }): Promise<WsTicketProbeResult>;
}

export function sanitizeActiveEnvResponse(raw: unknown): SafeActiveEnv {
  const parsed = ActiveEnvWireSchema.safeParse(raw);
  if (!parsed.success) {
    throw new ApiRequestError(
      502,
      "invalid_active_env",
      "Invalid active environment diagnostic response",
    );
  }
  return {
    provider: parsed.data.provider,
    accountMatched: parsed.data.accountId !== null && parsed.data.accountId.trim().length > 0,
    isolatedHomeConfigured: parsed.data.agyHome !== null && parsed.data.agyHome.trim().length > 0,
    environmentEntryCount: Object.keys(parsed.data.env).length,
    legacyFallbackUsed: parsed.data.legacyFallbackUsed,
  };
}

interface OriginRunnerStatusOptions {
  readonly signal?: AbortSignal;
  readonly onUnauthorized?: (code: string) => void;
  readonly onAuthLoss?: (status: 401 | 403, code?: string) => void;
}

export async function fetchOriginRunnerStatus(
  origin: string,
  opts: AbortSignal | OriginRunnerStatusOptions = {},
): Promise<RunnerStatusResponse> {
  const options: OriginRunnerStatusOptions = opts instanceof AbortSignal ? { signal: opts } : opts;
  const { signal, onUnauthorized, onAuthLoss } = options;
  const epoch = getComposerDraftAuthEpoch();
  let res: Response;
  try {
    res = await fetch(`${origin}/runner/status`, {
      method: "GET",
      credentials: "include",
      headers: { accept: "application/json" },
      ...(signal ? { signal } : {}),
    });
  } catch (err) {
    if (signal?.aborted) throw err;
    throw new ApiRequestError(0, "network", "Can't reach the Nara server");
  }
  if (!res.ok) {
    let lockedEpoch: number | undefined;
    if (res.status === 401 && epoch === getComposerDraftAuthEpoch()) {
      useConnectionStore.getState().setAuth("unauthorized");
      lockedEpoch = getComposerDraftAuthEpoch();
      onAuthLoss?.(401);
    }
    const payload = (await res.json().catch(() => null)) as {
      error?: string | { code?: string; message?: string };
    } | null;
    const errCode = typeof payload?.error === "string" ? payload.error : payload?.error?.code;
    const errMessage = typeof payload?.error === "string" ? payload.error : payload?.error?.message;
    if (
      onUnauthorized &&
      lockedEpoch === getComposerDraftAuthEpoch() &&
      useConnectionStore.getState().auth === "unauthorized"
    ) {
      onUnauthorized(errCode ?? "unauthorized");
    }
    throw new ApiRequestError(
      res.status,
      errCode ?? (res.status === 404 ? "not_found" : "http_error"),
      errMessage ?? `GET /runner/status failed (${res.status})`,
      capabilityDetails(payload),
    );
  }
  const json: unknown = await res.json();
  return RunnerStatusResponseSchema.parse(json);
}

export function httpDiagnosticsApi(
  http: Fetcher,
  origin: string,
  probeTicketedWs: (signal?: AbortSignal) => Promise<WsTicketProbeResult>,
  authCallbacks?: {
    readonly onUnauthorized?: (code: string) => void;
    readonly onAuthLoss?: (status: 401 | 403, code?: string) => void;
  },
): DiagnosticsApi {
  return {
    getActiveEnvSummary(query = {}, opts) {
      const params = new URLSearchParams();
      if (query.provider?.trim()) params.set("provider", query.provider.trim());
      if (query.accountId?.trim()) params.set("accountId", query.accountId.trim());
      const qs = params.size > 0 ? `?${params.toString()}` : "";
      return http.get(`/provider-accounts/active-env${qs}`, sanitizeActiveEnvResponse, opts);
    },
    getProviderContracts(opts) {
      return http.get("/providers/contracts", ProviderContractsResponseSchema.parse, opts);
    },
    getRunnerStatus(opts) {
      return fetchOriginRunnerStatus(origin, {
        signal: opts?.signal,
        onUnauthorized: authCallbacks?.onUnauthorized,
        onAuthLoss: authCallbacks?.onAuthLoss,
      });
    },
    getRealtimeAuthContext(opts) {
      return fetchRawAuthStatus(origin, opts?.signal);
    },
    probeTicketedWs(opts) {
      return probeTicketedWs(opts?.signal);
    },
  };
}

export function mockDiagnosticsApi(getProviderIds?: () => readonly string[]): DiagnosticsApi {
  return {
    async getActiveEnvSummary(query = {}) {
      const provider = query.provider?.trim() || "default";
      const matched = Boolean(query.accountId?.trim());
      return {
        provider,
        accountMatched: matched,
        isolatedHomeConfigured: false,
        environmentEntryCount: 0,
        legacyFallbackUsed: false,
      };
    },
    async getProviderContracts() {
      const ids = [...(getProviderIds?.() ?? [])];
      return {
        contracts: ids.map((id) => ({
          id,
          aliases: [],
          class: "official_cli" as const,
          enabled: true,
          disabled: false,
          invariantsValid: true,
          chatTurnAllowed: true,
          supportsChatTurns: true,
          readOnlySupported: true,
          auth: {
            allowsCliLogin: true,
            allowsApiKey: true,
            allowsUnauthenticatedLocal: false,
            allowsCredentialForwarding: false,
            requiresTlsForRemoteCredentials: true,
            forbidsTcpOnlyProbe: true,
          },
          modelEffort: {
            supportsReasoningEffort: true,
            forbidsImplicitSubstitution: true,
          },
          context: {
            supportsCompactionReporting: true,
            supportsResponseStylePresets: true,
            unknownUsageDistinctFromZero: true,
          },
          events: {
            supportsTurnStream: true,
            forbidsCompletionSpoofing: true,
          },
          checklist: {
            liveTodoStream: true,
            checklistIsCompletionTruth: false,
          },
          delegation: {
            afCodingDelegation: true,
            liveSubagentStream: true,
            parentOwnershipEnforced: true,
            childCannotEscalateParent: true,
          },
          cancelRecovery: {
            supportsTurnCancel: true,
            supportsIsolatedResume: true,
            disabledProviderForbidsResume: true,
          },
          usage: {
            unknownDistinctFromZero: true,
            deduplicatesReplayedEvents: true,
          },
          skillDelivery: {
            transport: "host" as const,
            hostBodyAndEventVerified: true,
            supported: true,
          },
        })),
        knownProviderIds: ids,
        defaultSkillTransport: "host",
      };
    },
    async getRunnerStatus() {
      return {
        runners: [
          {
            id: "home",
            backend: "local",
            home: true,
            runnerId: "runner-mock-1",
            sandboxRef: null,
            projectId: null,
            sessionId: null,
            state: "ready",
            version: "0.0.0",
            imageVersion: null,
            createdAt: "2026-12-01T00:00:00.000Z",
            lastSeenAt: "2026-12-01T00:01:00.000Z",
            lastError: null,
          },
        ],
      };
    },
    async getRealtimeAuthContext() {
      return {
        authenticated: true,
        signedIn: true,
        remote: false,
        mode: "loopback",
      };
    },
    async probeTicketedWs() {
      return {
        ok: true,
        expiresInSec: 60,
        expiresAt: new Date(Date.now() + 60_000).toISOString(),
        latencyMs: 4,
      };
    },
  };
}
