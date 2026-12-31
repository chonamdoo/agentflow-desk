import type {
  AutonomyLevel,
  ExecutionDecision,
  PolicyAutonomyRestriction,
  PolicyAutonomySource,
  ProviderInfo,
  Session,
  Settings,
  Snapshot,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { type PolicyEvaluateInput, useApiOrigin, useClient } from "@/lib/api";
import { useClientDisconnected } from "@/lib/offline-guard";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";

export type PermissionScopeUnconfirmedReason =
  | "offline"
  | "server_switching"
  | "loading"
  | "legacy_server"
  | "no_provider"
  | "no_target"
  | "unavailable";

export type PermissionScopeSnapshotStatus =
  | "ready"
  | "loading"
  | "server_switching"
  | "unavailable";

export type PermissionScopeResolution =
  | {
      readonly status: "confirmed";
      readonly requestedAutonomy: AutonomyLevel;
      readonly requestedAutonomySource: PolicyAutonomySource;
      readonly autonomyRestrictions: readonly PolicyAutonomyRestriction[];
      readonly effectiveAutonomy: AutonomyLevel;
      readonly narrowed: boolean;
    }
  | {
      readonly status: "denied";
      readonly requestedAutonomy: AutonomyLevel;
      readonly requestedAutonomySource: PolicyAutonomySource;
      readonly autonomyRestrictions: readonly PolicyAutonomyRestriction[];
      readonly code: string | null;
      readonly reason: string | null;
    }
  | {
      readonly status: "unconfirmed";
      readonly unconfirmedReason: PermissionScopeUnconfirmedReason;
      readonly denyCode: string | null;
      readonly denyReason: string | null;
    };

export type SessionEffectivePermissionScopeResolution =
  | {
      readonly status: "session_effective";
      readonly effectiveAutonomy: AutonomyLevel;
    }
  | Extract<PermissionScopeResolution, { readonly status: "unconfirmed" }>;

export type PermissionScopeDisplayResolution =
  | PermissionScopeResolution
  | SessionEffectivePermissionScopeResolution;

function unconfirmedResolution(
  unconfirmedReason: PermissionScopeUnconfirmedReason,
  denyCode: string | null = null,
  denyReason: string | null = null,
): Extract<PermissionScopeResolution, { readonly status: "unconfirmed" }> {
  return {
    status: "unconfirmed",
    unconfirmedReason,
    denyCode,
    denyReason,
  };
}

function hasAutonomyExplanation(
  decision: ExecutionDecision | null | undefined,
): decision is ExecutionDecision & {
  requestedAutonomy: AutonomyLevel;
  requestedAutonomySource: PolicyAutonomySource;
  autonomyRestrictions: PolicyAutonomyRestriction[];
} {
  return Boolean(
    decision &&
      decision.requestedAutonomy !== undefined &&
      decision.requestedAutonomySource !== undefined &&
      decision.autonomyRestrictions !== undefined,
  );
}

export function pickPolicyEvaluationProvider(params: {
  explicitProvider?: string | null;
  settings: Settings;
  runnerProviders: readonly ProviderInfo[];
  executionMatrix?: Snapshot["executionMatrix"];
}): string | null {
  const explicit = params.explicitProvider?.trim();
  if (explicit) return explicit;
  const disabled = new Set(params.settings.providers.disabled);
  const configuredDefault = params.settings.providers.agent.provider?.trim();
  if (configuredDefault && configuredDefault !== "auto" && !disabled.has(configuredDefault)) {
    return configuredDefault;
  }
  const enabledRunner = params.runnerProviders.find((p) => p.id && !disabled.has(p.id));
  if (enabledRunner) return enabledRunner.id;
  const matrixIds = params.executionMatrix ? Object.keys(params.executionMatrix) : [];
  const enabledMatrix = matrixIds.find((id) => id && !disabled.has(id));
  if (enabledMatrix) return enabledMatrix;
  if (params.runnerProviders[0]?.id) return params.runnerProviders[0].id;
  if (matrixIds[0]) return matrixIds[0];
  if (configuredDefault && configuredDefault !== "auto") return configuredDefault;
  return null;
}

export function resolvePermissionScope(params: {
  disconnected: boolean;
  serverSwitching: boolean;
  snapshotStatus?: PermissionScopeSnapshotStatus;
  hasPolicyApi: boolean;
  hasTarget: boolean;
  hasProvider: boolean;
  isLoading: boolean;
  isError: boolean;
  decision: ExecutionDecision | null | undefined;
}): PermissionScopeResolution {
  if (params.disconnected) {
    return unconfirmedResolution("offline");
  }
  if (params.serverSwitching || params.snapshotStatus === "server_switching") {
    return unconfirmedResolution("server_switching");
  }
  if (params.snapshotStatus === "loading") {
    return unconfirmedResolution("loading");
  }
  if (params.snapshotStatus === "unavailable") {
    return unconfirmedResolution("unavailable");
  }
  if (!params.hasTarget) {
    return unconfirmedResolution("no_target");
  }
  if (!params.hasProvider) {
    return unconfirmedResolution("no_provider");
  }
  if (!params.hasPolicyApi) {
    return unconfirmedResolution("unavailable");
  }
  if (params.isLoading) {
    return unconfirmedResolution("loading");
  }
  if (params.isError || !params.decision) {
    return unconfirmedResolution("unavailable");
  }
  if (!hasAutonomyExplanation(params.decision)) {
    return unconfirmedResolution(
      "legacy_server",
      params.decision.allowed ? null : params.decision.code,
      params.decision.allowed ? null : params.decision.reason,
    );
  }
  if (!params.decision.allowed || params.decision.effectiveAutonomy === null) {
    return {
      status: "denied",
      requestedAutonomy: params.decision.requestedAutonomy,
      requestedAutonomySource: params.decision.requestedAutonomySource,
      autonomyRestrictions: params.decision.autonomyRestrictions,
      code: params.decision.code,
      reason: params.decision.reason,
    };
  }
  return {
    status: "confirmed",
    requestedAutonomy: params.decision.requestedAutonomy,
    requestedAutonomySource: params.decision.requestedAutonomySource,
    autonomyRestrictions: params.decision.autonomyRestrictions,
    effectiveAutonomy: params.decision.effectiveAutonomy,
    narrowed: params.decision.autonomyRestrictions.length > 0,
  };
}

export function resolveSessionPermissionScope(params: {
  disconnected: boolean;
  serverSwitching: boolean;
  snapshotStatus: PermissionScopeSnapshotStatus;
  hasTarget: boolean;
  isLoading: boolean;
  isError: boolean;
  session: Session | null | undefined;
}): SessionEffectivePermissionScopeResolution {
  if (params.disconnected) {
    return unconfirmedResolution("offline");
  }
  if (params.serverSwitching || params.snapshotStatus === "server_switching") {
    return unconfirmedResolution("server_switching");
  }
  if (params.snapshotStatus === "loading") {
    return unconfirmedResolution("loading");
  }
  if (params.snapshotStatus === "unavailable") {
    return unconfirmedResolution("unavailable");
  }
  if (!params.hasTarget) {
    return unconfirmedResolution("no_target");
  }
  if (params.isLoading) {
    return unconfirmedResolution("loading");
  }
  if (params.isError || !params.session) {
    return unconfirmedResolution("unavailable");
  }
  if (!params.session.effectiveAutonomy) {
    return unconfirmedResolution("legacy_server");
  }
  return {
    status: "session_effective",
    effectiveAutonomy: params.session.effectiveAutonomy,
  };
}

function canonicalPolicyValue(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(canonicalPolicyValue);
  }
  if (value && typeof value === "object") {
    const record = value as Record<string, unknown>;
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(record).sort()) {
      sorted[key] = canonicalPolicyValue(record[key]);
    }
    return sorted;
  }
  return value;
}

export function buildPolicySettingsRevision(
  settings: Settings,
  executionMatrix?: Snapshot["executionMatrix"],
): string {
  return [
    settings.autonomy.ownerCap,
    settings.autonomy.unattendedCap,
    settings.autonomy.default,
    settings.providers.agent.provider,
    settings.providers.agent.model ?? "",
    settings.providers.pm.provider,
    settings.providers.pm.model ?? "",
    settings.automations.enabled ? "1" : "0",
    settings.providers.disabled.join(","),
    settings.providers.httpEndpointHosts.join(","),
    settings.providers.agyReadOnlySandbox === null
      ? "null"
      : settings.providers.agyReadOnlySandbox === undefined
        ? ""
        : settings.providers.agyReadOnlySandbox
          ? "1"
          : "0",
    JSON.stringify(canonicalPolicyValue(settings.providers.projects)),
    JSON.stringify(canonicalPolicyValue(settings.providers.allowlist)),
    JSON.stringify(canonicalPolicyValue(settings.providers.defaultModels)),
    JSON.stringify(settings.providers.blackboxModels),
    executionMatrix ? JSON.stringify(canonicalPolicyValue(executionMatrix)) : "",
  ].join("|");
}

export function selectPolicyAccountScope(state: {
  readonly accountScope: string | null;
  readonly draftScope: {
    readonly accountScope: string | null;
    readonly deviceId: string | null;
  } | null;
}): string {
  const account = state.accountScope ?? "";
  const draftAccount = state.draftScope?.accountScope ?? "";
  const deviceId = state.draftScope?.deviceId ?? "";
  return `${account}\0${draftAccount}\0${deviceId}`;
}

export function usePolicyAutonomyScope(params: {
  input: PolicyEvaluateInput | null;
  hasTarget?: boolean;
  scopeRevision?: string;
  active?: boolean;
  snapshotStatus?: PermissionScopeSnapshotStatus;
}) {
  const client = useClient();
  const origin = useApiOrigin();
  const disconnected = useClientDisconnected();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore(selectPolicyAccountScope);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const serverSwitching = hostOriginExpired || checkingDrafts;
  const active = params.active ?? true;
  const snapshotStatus = params.snapshotStatus ?? "ready";
  const hasTarget = params.hasTarget ?? true;
  const hasProvider = Boolean(params.input?.provider);
  const policy = client.sessionPolicy;
  const enabled =
    active &&
    !disconnected &&
    !serverSwitching &&
    snapshotStatus === "ready" &&
    Boolean(policy) &&
    hasTarget &&
    hasProvider;

  const query = useQuery({
    queryKey: [
      "policy-autonomy-scope",
      origin,
      hostInstanceId,
      accountScope,
      hostMode,
      connectionPeriod,
      params.scopeRevision ?? "",
      params.input,
    ],
    enabled,
    retry: false,
    staleTime: 0,
    gcTime: 0,
    networkMode: "always",
    queryFn: async ({ signal }) => {
      if (!policy || !params.input) {
        throw new Error("Policy evaluation unavailable");
      }
      const guard = captureConnectionResponseGuard();
      const expectedAccountScope = selectPolicyAccountScope(useConnectionStore.getState());
      const expectedHostMode = useConnectionStore.getState().hostMode;
      const decision = await policy.evaluate(params.input, { signal });
      const latestConn = useConnectionStore.getState();
      if (
        signal.aborted ||
        !isConnectionResponseGuardCurrent(guard) ||
        latestConn.checkingDrafts ||
        selectPolicyAccountScope(latestConn) !== expectedAccountScope ||
        latestConn.hostMode !== expectedHostMode
      ) {
        throw new Error("Connection scope changed while evaluating policy permissions");
      }
      return decision;
    },
  });

  const resolution = resolvePermissionScope({
    disconnected,
    serverSwitching,
    snapshotStatus,
    hasPolicyApi: Boolean(policy),
    hasTarget,
    hasProvider,
    isLoading: enabled && (query.isPending || query.isFetching),
    isError: query.isError,
    decision: query.data,
  });

  return {
    resolution,
    canRefetch: enabled,
    isFetching: query.isFetching,
    refetch: () => {
      if (enabled) void query.refetch();
    },
  };
}

export function useSessionEffectiveAutonomyScope(params: {
  sessionId: string | null;
  active: boolean;
  snapshotStatus: PermissionScopeSnapshotStatus;
  scopeRevision?: string;
}) {
  const client = useClient();
  const origin = useApiOrigin();
  const disconnected = useClientDisconnected();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore(selectPolicyAccountScope);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const serverSwitching = hostOriginExpired || checkingDrafts;
  const hasTarget = Boolean(params.sessionId);
  const enabled =
    params.active &&
    !disconnected &&
    !serverSwitching &&
    params.snapshotStatus === "ready" &&
    hasTarget;

  const query = useQuery({
    queryKey: [
      "session-effective-autonomy-scope",
      origin,
      hostInstanceId,
      accountScope,
      connectionPeriod,
      params.scopeRevision ?? "",
      params.sessionId ?? "",
    ],
    enabled,
    retry: false,
    staleTime: 0,
    gcTime: 0,
    networkMode: "always",
    queryFn: async ({ signal }) => {
      if (!params.sessionId) {
        return null;
      }
      const guard = captureConnectionResponseGuard();
      const expectedAccountScope = selectPolicyAccountScope(useConnectionStore.getState());
      const sessions = await client.getSessions([params.sessionId]);
      const latestConn = useConnectionStore.getState();
      if (
        signal.aborted ||
        !isConnectionResponseGuardCurrent(guard) ||
        latestConn.checkingDrafts ||
        selectPolicyAccountScope(latestConn) !== expectedAccountScope
      ) {
        throw new Error("Connection scope changed while loading session permissions");
      }
      return sessions.find((session) => session.id === params.sessionId) ?? null;
    },
  });

  const resolution = resolveSessionPermissionScope({
    disconnected,
    serverSwitching,
    snapshotStatus: params.snapshotStatus,
    hasTarget,
    isLoading: enabled && (query.isPending || query.isFetching),
    isError: query.isError,
    session: query.data,
  });

  return {
    resolution,
    canRefetch: enabled,
    isFetching: query.isFetching,
    refetch: () => {
      if (enabled) void query.refetch();
    },
  };
}
