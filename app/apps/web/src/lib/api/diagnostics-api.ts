import { RunnerRecord } from "@codeden/contracts";
import { z } from "zod";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { ApiRequestError, capabilityDetails, type Fetcher } from "./http";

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

const RunnerStatusResponseSchema = z.object({
  runners: z.array(RunnerRecord),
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
  probeTicketedWs(opts?: { readonly signal?: AbortSignal }): Promise<WsTicketProbeResult>;
}

export function sanitizeActiveEnvResponse(raw: unknown): SafeActiveEnv {
  const parsed = ActiveEnvWireSchema.parse(raw);
  return {
    provider: parsed.provider,
    accountMatched: parsed.accountId !== null && parsed.accountId.trim().length > 0,
    isolatedHomeConfigured: parsed.agyHome !== null && parsed.agyHome.trim().length > 0,
    environmentEntryCount: Object.keys(parsed.env).length,
    legacyFallbackUsed: parsed.legacyFallbackUsed,
  };
}

interface OriginRunnerStatusOptions {
  readonly signal?: AbortSignal;
  readonly onUnauthorized?: (code: string) => void;
  readonly onAuthLoss?: (status: 401 | 403) => void;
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
    throw new ApiRequestError(0, "network", "Can't reach the AgentFlow server");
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
    readonly onAuthLoss?: (status: 401 | 403) => void;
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
    probeTicketedWs(opts) {
      return probeTicketedWs(opts?.signal);
    },
  };
}

export function mockDiagnosticsApi(): DiagnosticsApi {
  return {
    async getActiveEnvSummary(query = {}) {
      const provider = query.provider?.trim() || "agy";
      return {
        provider,
        accountMatched: provider === "agy",
        isolatedHomeConfigured: provider === "agy",
        environmentEntryCount: provider === "agy" ? 2 : 0,
        legacyFallbackUsed: false,
      };
    },
    async getProviderContracts() {
      return {
        contracts: [
          {
            id: "claude",
            aliases: ["claude-code"],
            class: "official_cli",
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
              transport: "host",
              hostBodyAndEventVerified: true,
              supported: true,
            },
          },
        ],
        knownProviderIds: ["claude", "codex", "agy"],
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
            state: "connected",
            version: "0.0.0",
            imageVersion: null,
            createdAt: "2026-12-01T00:00:00.000Z",
            lastSeenAt: "2026-12-01T00:01:00.000Z",
            lastError: null,
          },
        ],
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
