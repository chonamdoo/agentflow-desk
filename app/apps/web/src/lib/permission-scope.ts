import type {
  AutonomyLevel,
  ExecutionDecision,
  PolicyAutonomyRestriction,
  PolicyAutonomySource,
  ProviderInfo,
  Settings,
  Snapshot,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { type PolicyEvaluateInput, useApiOrigin, useClient } from "@/lib/api";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useConnectionStore } from "@/stores/connection";

export type PermissionScopeUnconfirmedReason =
  | "offline"
  | "server_switching"
  | "loading"
  | "legacy_server"
  | "no_provider"
  | "no_target"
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
  hasPolicyApi: boolean;
  hasTarget: boolean;
  hasProvider: boolean;
  isLoading: boolean;
  isError: boolean;
  decision: ExecutionDecision | null | undefined;
}): PermissionScopeResolution {
  if (params.disconnected) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "offline",
      denyCode: null,
      denyReason: null,
    };
  }
  if (params.serverSwitching) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "server_switching",
      denyCode: null,
      denyReason: null,
    };
  }
  if (!params.hasTarget) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "no_target",
      denyCode: null,
      denyReason: null,
    };
  }
  if (!params.hasProvider) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "no_provider",
      denyCode: null,
      denyReason: null,
    };
  }
  if (!params.hasPolicyApi) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "unavailable",
      denyCode: null,
      denyReason: null,
    };
  }
  if (params.isLoading) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "loading",
      denyCode: null,
      denyReason: null,
    };
  }
  if (params.isError || !params.decision) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "unavailable",
      denyCode: null,
      denyReason: null,
    };
  }
  if (!hasAutonomyExplanation(params.decision)) {
    return {
      status: "unconfirmed",
      unconfirmedReason: "legacy_server",
      denyCode: params.decision.allowed ? null : params.decision.code,
      denyReason: params.decision.allowed ? null : params.decision.reason,
    };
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

export function usePolicyAutonomyScope(params: {
  input: PolicyEvaluateInput | null;
  hasTarget?: boolean;
  scopeRevision?: string;
}) {
  const client = useClient();
  const origin = useApiOrigin();
  const disconnected = useClientDisconnected();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const serverSwitching = hostOriginExpired || checkingDrafts;
  const hasTarget = params.hasTarget ?? true;
  const hasProvider = Boolean(params.input?.provider);
  const policy = client.sessionPolicy;
  const enabled = !disconnected && !serverSwitching && Boolean(policy) && hasTarget && hasProvider;

  const query = useQuery({
    queryKey: [
      "policy-autonomy-scope",
      origin,
      hostInstanceId,
      connectionPeriod,
      params.scopeRevision ?? "",
      params.input,
    ],
    enabled,
    retry: false,
    staleTime: 0,
    gcTime: 0,
    networkMode: "always",
    queryFn: ({ signal }) => {
      if (!policy || !params.input) {
        throw new Error("Policy evaluation unavailable");
      }
      return policy.evaluate(params.input, { signal });
    },
  });

  const resolution = resolvePermissionScope({
    disconnected,
    serverSwitching,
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
