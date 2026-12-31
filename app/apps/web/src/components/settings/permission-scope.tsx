import type {
  Automation,
  AutonomyLevel,
  PolicyAutonomyRestrictionReason,
  PolicyAutonomySource,
  Project,
  ProviderInfo,
  Session,
} from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronRight, Info, RefreshCw } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { KeyValueList } from "@/components/ui/card";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { PolicyEvaluateInput } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import {
  type PermissionScopeDisplayResolution,
  type PermissionScopeSnapshotStatus,
  type PermissionScopeUnconfirmedReason,
  pickPolicyEvaluationProvider,
  usePolicyAutonomyScope,
  useSessionEffectiveAutonomyScope,
} from "@/lib/permission-scope";
import { useSnapshot } from "@/lib/queries";
import { getSnapshotHost } from "@/lib/snapshot-inbox";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";

type InspectScope = "default" | "project" | "session" | "pm" | "unattended";

const EMPTY_PROJECTS: Project[] = [];
const EMPTY_SESSIONS: Session[] = [];
const EMPTY_AUTOMATIONS: Automation[] = [];
const EMPTY_PROVIDERS: ProviderInfo[] = [];
const NO_PROJECT_SENTINEL = "__none__";
const DEFAULT_UNATTENDED_SENTINEL = "__default__";

const SOURCE_KEY: Record<PolicyAutonomySource, MessageKey> = {
  request: "settings.permScope.source.request",
  project_override: "settings.permScope.source.project_override",
  global_default: "settings.permScope.source.global_default",
  role_default: "settings.permScope.source.role_default",
  automation_approved: "settings.permScope.source.automation_approved",
  surface_default: "settings.permScope.source.surface_default",
};

const SOURCE_REASON_KEY: Record<PolicyAutonomySource, MessageKey> = {
  request: "settings.permScope.reason.source.request",
  project_override: "settings.permScope.reason.source.project_override",
  global_default: "settings.permScope.reason.source.global_default",
  role_default: "settings.permScope.reason.source.role_default",
  automation_approved: "settings.permScope.reason.source.automation_approved",
  surface_default: "settings.permScope.reason.source.surface_default",
};

const RESTRICTION_KEY: Record<PolicyAutonomyRestrictionReason, MessageKey> = {
  plan_mode: "settings.permScope.restriction.plan_mode",
  role_read_only: "settings.permScope.restriction.role_read_only",
  owner_cap: "settings.permScope.restriction.owner_cap",
  unattended_cap: "settings.permScope.restriction.unattended_cap",
  blackbox_cap: "settings.permScope.restriction.blackbox_cap",
  parent_cap: "settings.permScope.restriction.parent_cap",
  non_owner_grant: "settings.permScope.restriction.non_owner_grant",
};

const UNCONFIRMED_REASON_KEY: Record<PermissionScopeUnconfirmedReason, MessageKey> = {
  offline: "settings.permScope.unconfirmed.offline",
  server_switching: "settings.permScope.unconfirmed.server_switching",
  loading: "settings.permScope.unconfirmed.loading",
  legacy_server: "settings.permScope.unconfirmed.legacy_server",
  no_provider: "settings.permScope.unconfirmed.no_provider",
  no_target: "settings.permScope.unconfirmed.no_target",
  unavailable: "settings.permScope.unconfirmed.unavailable",
};

const UNCONFIRMED_STEP_KEY: Record<PermissionScopeUnconfirmedReason, MessageKey> = {
  offline: "settings.permScope.step.offline",
  server_switching: "settings.permScope.step.server_switching",
  loading: "settings.permScope.step.loading",
  legacy_server: "settings.permScope.step.legacy_server",
  no_provider: "settings.permScope.step.no_provider",
  no_target: "settings.permScope.step.no_target",
  unavailable: "settings.permScope.step.unavailable",
};

const LEVEL_KEY: Record<AutonomyLevel, MessageKey> = {
  read_only: "composer.level.read_only",
  supervised: "composer.level.supervised",
  auto: "composer.level.auto",
  full: "composer.level.full",
};

function badgeForResolution(
  resolution: PermissionScopeDisplayResolution,
  t: (key: MessageKey) => string,
): { label: string; tone: DsStatusTone } {
  if (resolution.status === "unconfirmed") {
    const idle =
      resolution.unconfirmedReason === "loading" ||
      resolution.unconfirmedReason === "server_switching" ||
      resolution.unconfirmedReason === "no_target";
    return {
      label: t("settings.permScope.badge.unconfirmed"),
      tone: idle ? "idle" : "failed",
    };
  }
  if (resolution.status === "session_effective") {
    return {
      label: t("settings.permScope.badge.sessionEffective"),
      tone: "idle",
    };
  }
  if (resolution.status === "denied") {
    return {
      label: t("settings.permScope.badge.denied"),
      tone: "failed",
    };
  }
  if (resolution.narrowed) {
    return {
      label: t("settings.permScope.badge.narrowed"),
      tone: "needs",
    };
  }
  if (resolution.requestedAutonomySource === "project_override") {
    return {
      label: t("settings.permScope.badge.projectOverride"),
      tone: "running",
    };
  }
  if (resolution.requestedAutonomySource === "role_default") {
    return {
      label: t("settings.permScope.badge.roleDefault"),
      tone: "idle",
    };
  }
  return {
    label: t("settings.permScope.badge.confirmed"),
    tone: "done",
  };
}

function automationExplicitProvider(automation: Automation | undefined): string | null {
  if (!automation) return null;
  if (automation.action.type === "start_session") {
    return automation.action.provider ?? null;
  }
  if (automation.action.type === "triage") {
    return automation.action.policy?.provider ?? null;
  }
  return null;
}

function PermissionScopeDecisionBody({
  resolution,
  compact = false,
  canRefetch,
  isFetching,
  onRefetch,
  testIdPrefix,
}: {
  resolution: PermissionScopeDisplayResolution;
  compact?: boolean;
  canRefetch: boolean;
  isFetching: boolean;
  onRefetch: () => void;
  testIdPrefix: string;
}) {
  const { t } = useI18n();
  const badge = badgeForResolution(resolution, t);

  const requestedText =
    resolution.status === "unconfirmed" || resolution.status === "session_effective"
      ? t("settings.permScope.value.unconfirmed")
      : `${t(LEVEL_KEY[resolution.requestedAutonomy])} · ${t(SOURCE_KEY[resolution.requestedAutonomySource])}`;

  const effectiveText =
    resolution.status === "confirmed" || resolution.status === "session_effective"
      ? t(LEVEL_KEY[resolution.effectiveAutonomy])
      : resolution.status === "denied"
        ? resolution.code
          ? t("settings.permScope.value.deniedWithCode", { code: resolution.code })
          : t("settings.permScope.value.denied")
        : t("settings.permScope.value.unconfirmedNoGuess");

  const reasonText = (() => {
    if (resolution.status === "unconfirmed") {
      const base = t(UNCONFIRMED_REASON_KEY[resolution.unconfirmedReason]);
      return resolution.denyReason ? `${base} (${resolution.denyReason})` : base;
    }
    if (resolution.status === "session_effective") {
      return t("settings.permScope.reason.sessionEffective");
    }
    if (resolution.status === "denied") {
      return resolution.reason ?? t("settings.permScope.reason.deniedFallback");
    }
    if (resolution.autonomyRestrictions.length > 0) {
      const summary = resolution.autonomyRestrictions
        .map((item) => `${t(RESTRICTION_KEY[item.reason])} (${t(LEVEL_KEY[item.cap])})`)
        .join(", ");
      return t("settings.permScope.reason.narrowed", { restrictions: summary });
    }
    return t(SOURCE_REASON_KEY[resolution.requestedAutonomySource]);
  })();

  const chainSteps: readonly {
    readonly key: string;
    readonly label: string;
    readonly tone: "default" | "cap" | "final" | "unknown";
  }[] =
    resolution.status === "unconfirmed"
      ? [
          {
            key: "lookup",
            label: t("settings.permScope.chain.lookup", {
              value: t(UNCONFIRMED_STEP_KEY[resolution.unconfirmedReason]),
            }),
            tone: "unknown",
          },
          {
            key: "final",
            label: t("settings.permScope.chain.final", {
              value: t("settings.permScope.value.unconfirmed"),
            }),
            tone: "unknown",
          },
        ]
      : resolution.status === "session_effective"
        ? [
            {
              key: "source",
              label: t("settings.permScope.chain.sessionSourceUnconfirmed"),
              tone: "unknown",
            },
            {
              key: "final",
              label: t("settings.permScope.chain.final", {
                value: t(LEVEL_KEY[resolution.effectiveAutonomy]),
              }),
              tone: "final",
            },
          ]
        : [
            {
              key: "source",
              label: `${t(SOURCE_KEY[resolution.requestedAutonomySource])}: ${t(LEVEL_KEY[resolution.requestedAutonomy])}`,
              tone: "default",
            },
            ...resolution.autonomyRestrictions.map((item, idx) => ({
              key: `restriction-${item.reason}-${idx}`,
              label: `${t(RESTRICTION_KEY[item.reason])}: ${t(LEVEL_KEY[item.cap])}`,
              tone: "cap" as const,
            })),
            {
              key: "final",
              label: t("settings.permScope.chain.final", {
                value:
                  resolution.status === "confirmed"
                    ? t(LEVEL_KEY[resolution.effectiveAutonomy])
                    : t("settings.permScope.value.denied"),
              }),
              tone: resolution.status === "confirmed" ? "final" : "unknown",
            },
          ];

  return (
    <div
      data-testid={`${testIdPrefix}-result`}
      data-scope-status={resolution.status}
      data-unconfirmed-reason={
        resolution.status === "unconfirmed" ? resolution.unconfirmedReason : undefined
      }
      className={cn(
        "space-y-[var(--s3u)]",
        compact
          ? "mt-[var(--s3u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-[var(--s3u)]"
          : "px-[var(--s4u)] py-[var(--s3u)]",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
        <div className="flex min-w-0 flex-wrap items-center gap-[var(--s2u)]">
          {compact && (
            <span className="t-2xs font-medium text-[var(--fg)]">
              {t("settings.permScope.projectInlineTitle")}
            </span>
          )}
          <Badge tone={badge.tone} data-testid={`${testIdPrefix}-badge`}>
            {badge.label}
          </Badge>
        </div>
        <Button
          type="button"
          size="xs"
          variant="outline"
          disabled={!canRefetch || isFetching}
          data-testid={`${testIdPrefix}-recheck`}
          onClick={onRefetch}
        >
          <RefreshCw className={cn("size-3", isFetching && "animate-spin")} aria-hidden="true" />
          <span>{t("settings.permScope.recheck")}</span>
        </Button>
      </div>
      <KeyValueList
        data-testid={`${testIdPrefix}-kv`}
        items={[
          {
            key: "requested",
            label: t("settings.permScope.field.requested"),
            value: <span data-testid={`${testIdPrefix}-requested`}>{requestedText}</span>,
          },
          {
            key: "effective",
            label: t("settings.permScope.field.effective"),
            value: (
              <span
                data-testid={`${testIdPrefix}-effective`}
                className={cn(
                  "font-medium",
                  resolution.status === "unconfirmed" || resolution.status === "denied"
                    ? "text-[var(--failed)]"
                    : resolution.status === "confirmed" && resolution.narrowed
                      ? "text-[var(--needs)]"
                      : "text-[var(--fg)]",
                )}
              >
                {effectiveText}
              </span>
            ),
          },
          {
            key: "reason",
            label: t("settings.permScope.field.reason"),
            value: (
              <span data-testid={`${testIdPrefix}-reason`} className="text-[var(--fg3)]">
                {reasonText}
              </span>
            ),
          },
        ]}
      />
      <ol
        aria-label={t("settings.permScope.chainLabel")}
        data-testid={`${testIdPrefix}-chain`}
        className="flex flex-wrap items-center gap-[var(--s1_5u)]"
      >
        {chainSteps.map((step, index) => (
          <li key={step.key} className="inline-flex items-center gap-[var(--s1_5u)]">
            {index > 0 && (
              <ChevronRight className="size-3 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
            )}
            <span
              data-chain-tone={step.tone}
              className={cn(
                "chip t-3xs",
                step.tone === "cap" && "text-[var(--needs)]",
                step.tone === "unknown" && "text-[var(--failed)]",
                step.tone === "final" && "font-medium text-[var(--fg)]",
              )}
            >
              {step.label}
            </span>
          </li>
        ))}
      </ol>
      {!compact && (
        <p className="t-2xs ink3 flex items-center gap-[var(--s1_5u)]">
          <Info className="size-3.5 shrink-0" aria-hidden="true" />
          <span>{t("settings.permScope.readOnlyFoot")}</span>
        </p>
      )}
    </div>
  );
}

function usePermissionSnapshot() {
  const queryClient = useQueryClient();
  const snapshotQuery = useSnapshot();
  const disconnected = useClientDisconnected();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const serverSwitching = hostOriginExpired || checkingDrafts;
  const snapshotHost = getSnapshotHost(queryClient);
  const snapshotHostMismatch = snapshotHost !== undefined && snapshotHost !== hostInstanceId;

  const snapshotStatus: PermissionScopeSnapshotStatus = snapshotHostMismatch
    ? "server_switching"
    : snapshotQuery.isPending
      ? "loading"
      : snapshotQuery.isError
        ? "unavailable"
        : "ready";
  return { snapshotQuery, snapshotHostMismatch, serverSwitching, disconnected, snapshotStatus };
}

export function PermissionScopeSections() {
  const { t } = useI18n();
  const { settings } = useSettings();
  const { snapshotQuery, snapshotHostMismatch, serverSwitching, disconnected, snapshotStatus } =
    usePermissionSnapshot();
  const sessionSnapshotStatus: PermissionScopeSnapshotStatus =
    snapshotStatus === "ready" && snapshotQuery.isFetching ? "loading" : snapshotStatus;

  const allProjects = snapshotQuery.data?.projects ?? EMPTY_PROJECTS;
  const allSessions = snapshotQuery.data?.sessions ?? EMPTY_SESSIONS;
  const allAutomations = snapshotQuery.data?.automations ?? EMPTY_AUTOMATIONS;
  const runnerProviders = snapshotQuery.data?.runner.providers ?? EMPTY_PROVIDERS;
  const executionMatrix = snapshotQuery.data?.executionMatrix;

  const activeProjects = useMemo(
    () => allProjects.filter((project) => project.archivedAt === null),
    [allProjects],
  );
  const openSessions = useMemo(
    () => allSessions.filter((session) => session.archivedAt === null),
    [allSessions],
  );

  const [scope, setScope] = useState<InspectScope>("default");
  const [selectedProjectId, setSelectedProjectId] = useState<string>("");
  const [selectedSessionId, setSelectedSessionId] = useState<string>("");
  const [selectedPmProjectId, setSelectedPmProjectId] = useState<string>(NO_PROJECT_SENTINEL);
  const [selectedAutomationId, setSelectedAutomationId] = useState<string>(
    DEFAULT_UNATTENDED_SENTINEL,
  );

  const activeProject = useMemo(
    () => activeProjects.find((p) => p.id === selectedProjectId) ?? activeProjects[0] ?? null,
    [activeProjects, selectedProjectId],
  );
  const activeSession = useMemo(
    () => openSessions.find((s) => s.id === selectedSessionId) ?? openSessions[0] ?? null,
    [openSessions, selectedSessionId],
  );
  const activeSessionProject = useMemo(
    () =>
      activeSession?.projectId
        ? (allProjects.find((p) => p.id === activeSession.projectId) ?? null)
        : null,
    [allProjects, activeSession?.projectId],
  );
  const activePmProject = useMemo(
    () =>
      selectedPmProjectId === NO_PROJECT_SENTINEL
        ? null
        : (activeProjects.find((p) => p.id === selectedPmProjectId) ?? null),
    [activeProjects, selectedPmProjectId],
  );
  const activeAutomation = useMemo(
    () =>
      selectedAutomationId === DEFAULT_UNATTENDED_SENTINEL
        ? undefined
        : allAutomations.find((a) => a.id === selectedAutomationId),
    [allAutomations, selectedAutomationId],
  );

  const { input, hasTarget, scopeRevision } = useMemo<{
    input: PolicyEvaluateInput | null;
    hasTarget: boolean;
    scopeRevision: string;
  }>(() => {
    const baseRevision = [
      settings.autonomy.ownerCap,
      settings.autonomy.unattendedCap,
      settings.autonomy.default,
      settings.providers.agent.provider,
      settings.providers.agent.model,
      settings.providers.pm.provider,
      settings.providers.pm.model,
      settings.automations.enabled,
      settings.providers.disabled.join(","),
    ].join("|");

    if (scope === "session") {
      return {
        hasTarget: false,
        input: null,
        scopeRevision: `${baseRevision}|session`,
      };
    }

    if (scope === "default") {
      const provider = pickPolicyEvaluationProvider({
        settings,
        runnerProviders,
        executionMatrix,
      });
      return {
        hasTarget: true,
        input: provider ? { provider, surface: "session", role: "agent" } : null,
        scopeRevision: `${baseRevision}|default`,
      };
    }

    if (scope === "project") {
      if (!activeProject) {
        return { hasTarget: false, input: null, scopeRevision: `${baseRevision}|project:none` };
      }
      const provider = pickPolicyEvaluationProvider({
        explicitProvider: activeProject.defaultProvider,
        settings,
        runnerProviders,
        executionMatrix,
      });
      return {
        hasTarget: true,
        input: provider
          ? {
              provider,
              surface: "session",
              role: "agent",
              projectId: activeProject.id,
            }
          : null,
        scopeRevision: `${baseRevision}|project:${activeProject.id}:${activeProject.autonomy ?? "inherit"}:${activeProject.defaultProvider ?? ""}`,
      };
    }

    if (scope === "pm") {
      const provider = pickPolicyEvaluationProvider({
        explicitProvider: activePmProject?.defaultProvider,
        settings,
        runnerProviders,
        executionMatrix,
      });
      return {
        hasTarget: true,
        input: provider
          ? {
              provider,
              surface: "session",
              role: "pm",
              ...(activePmProject ? { projectId: activePmProject.id } : {}),
            }
          : null,
        scopeRevision: `${baseRevision}|pm:${activePmProject?.id ?? "global"}`,
      };
    }

    const automationProjectId =
      activeAutomation?.target.type === "project" ? activeAutomation.target.projectId : undefined;
    const provider = pickPolicyEvaluationProvider({
      explicitProvider: automationExplicitProvider(activeAutomation),
      settings,
      runnerProviders,
      executionMatrix,
    });
    return {
      hasTarget: true,
      input: provider
        ? {
            provider,
            surface: "automation",
            ...(activeAutomation ? { automationId: activeAutomation.id } : {}),
            ...(automationProjectId ? { projectId: automationProjectId } : {}),
          }
        : null,
      scopeRevision: `${baseRevision}|unattended:${activeAutomation?.id ?? "default"}:${activeAutomation?.approvedAutonomy ?? ""}`,
    };
  }, [
    scope,
    settings,
    runnerProviders,
    executionMatrix,
    activeProject,
    activePmProject,
    activeAutomation,
  ]);

  const sessionScopeRevision = activeSession
    ? [
        settings.autonomy.ownerCap,
        settings.autonomy.unattendedCap,
        settings.autonomy.default,
        activeSessionProject?.autonomy ?? "inherit",
        activeSessionProject?.archivedAt ?? "",
        activeSession.id,
        activeSession.autonomy,
        activeSession.effectiveAutonomy ?? "",
        activeSession.planMode ? "1" : "0",
        activeSession.role,
        activeSession.forkedFrom?.kind ?? "",
        activeSession.updatedAt,
      ].join("|")
    : "none";

  const policyScopeQuery = usePolicyAutonomyScope({
    input,
    hasTarget,
    scopeRevision,
    active: scope !== "session",
    snapshotStatus,
  });
  const sessionScopeQuery = useSessionEffectiveAutonomyScope({
    sessionId: activeSession?.id ?? null,
    active: scope === "session",
    snapshotStatus: sessionSnapshotStatus,
    scopeRevision: sessionScopeRevision,
  });

  const isSessionScope = scope === "session";
  const resolution: PermissionScopeDisplayResolution = isSessionScope
    ? sessionScopeQuery.resolution
    : policyScopeQuery.resolution;
  const canRetrySnapshot =
    !disconnected &&
    !serverSwitching &&
    (isSessionScope ? sessionSnapshotStatus !== "ready" : snapshotStatus !== "ready");
  const canRefetch = isSessionScope
    ? sessionScopeQuery.canRefetch || canRetrySnapshot
    : policyScopeQuery.canRefetch || canRetrySnapshot;
  const isFetching = isSessionScope
    ? sessionScopeQuery.isFetching || snapshotQuery.isFetching
    : policyScopeQuery.isFetching || (!snapshotQuery.data && snapshotQuery.isFetching);
  const handleRefetch = () => {
    if (isSessionScope) {
      if (disconnected || serverSwitching) return;
      void snapshotQuery.refetch();
      if (sessionScopeQuery.canRefetch) {
        sessionScopeQuery.refetch();
      }
      return;
    }
    if (snapshotStatus !== "ready") {
      if (!disconnected && !serverSwitching) {
        void snapshotQuery.refetch();
      }
      return;
    }
    policyScopeQuery.refetch();
  };

  const scopeTableRows: readonly {
    readonly key: string;
    readonly label: MessageKey;
    readonly help: MessageKey;
    readonly scopeLabel: MessageKey;
    readonly tone: DsStatusTone;
  }[] = [
    {
      key: "caps",
      label: "settings.permScope.table.caps.label",
      help: "settings.permScope.table.caps.help",
      scopeLabel: "settings.permScope.table.scope.server",
      tone: "idle",
    },
    {
      key: "default",
      label: "settings.permScope.table.default.label",
      help: "settings.permScope.table.default.help",
      scopeLabel: "settings.permScope.table.scope.server",
      tone: "idle",
    },
    {
      key: "project",
      label: "settings.permScope.table.project.label",
      help: "settings.permScope.table.project.help",
      scopeLabel: "settings.permScope.table.scope.project",
      tone: "running",
    },
    {
      key: "session",
      label: "settings.permScope.table.session.label",
      help: "settings.permScope.table.session.help",
      scopeLabel: "settings.permScope.table.scope.session",
      tone: "idle",
    },
    {
      key: "notifications",
      label: "settings.permScope.table.notifications.label",
      help: "settings.permScope.table.notifications.help",
      scopeLabel: "settings.permScope.table.scope.browser",
      tone: "needs",
    },
    {
      key: "microphone",
      label: "settings.permScope.table.microphone.label",
      help: "settings.permScope.table.microphone.help",
      scopeLabel: "settings.permScope.table.scope.browser",
      tone: "needs",
    },
  ];

  return (
    <>
      <SettingsSection
        testId="permission-scope-policy"
        title={t("settings.permScope.title")}
        description={t("settings.permScope.desc")}
      >
        <SettingRow
          label={t("settings.permScope.scopeLabel")}
          help={t("settings.permScope.scopeHelp")}
          stacked
        >
          <Segmented<InspectScope>
            wrap
            testId="permission-scope-selector"
            value={scope}
            onChange={setScope}
            options={[
              { value: "default", label: t("settings.permScope.scope.default") },
              { value: "project", label: t("settings.permScope.scope.project") },
              { value: "session", label: t("settings.permScope.scope.session") },
              { value: "pm", label: t("settings.permScope.scope.pm") },
              { value: "unattended", label: t("settings.permScope.scope.unattended") },
            ]}
          />
          {scope === "project" && activeProjects.length > 0 && activeProject && (
            <div className="max-w-full sm:max-w-xs">
              <Select value={activeProject.id} onValueChange={setSelectedProjectId}>
                <SelectTrigger
                  aria-label={t("settings.permScope.target.project")}
                  data-testid="permission-scope-project-select"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {activeProjects.map((project) => (
                    <SelectItem key={project.id} value={project.id}>
                      {project.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
          {scope === "session" &&
            !snapshotHostMismatch &&
            openSessions.length > 0 &&
            activeSession && (
              <div className="max-w-full sm:max-w-xs">
                <Select value={activeSession.id} onValueChange={setSelectedSessionId}>
                  <SelectTrigger
                    aria-label={t("settings.permScope.target.session")}
                    data-testid="permission-scope-session-select"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {openSessions.map((session) => (
                      <SelectItem key={session.id} value={session.id}>
                        {session.title ?? session.purpose ?? t("footer.untitledRecent")}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            )}
          {scope === "pm" && activeProjects.length > 0 && (
            <div className="max-w-full sm:max-w-xs">
              <Select value={selectedPmProjectId} onValueChange={setSelectedPmProjectId}>
                <SelectTrigger
                  aria-label={t("settings.permScope.target.project")}
                  data-testid="permission-scope-pm-project-select"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={NO_PROJECT_SENTINEL}>
                    {t("settings.permScope.target.noProject")}
                  </SelectItem>
                  {activeProjects.map((project) => (
                    <SelectItem key={project.id} value={project.id}>
                      {project.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
          {scope === "unattended" && allAutomations.length > 0 && (
            <div className="max-w-full sm:max-w-xs">
              <Select value={selectedAutomationId} onValueChange={setSelectedAutomationId}>
                <SelectTrigger
                  aria-label={t("settings.permScope.target.automation")}
                  data-testid="permission-scope-automation-select"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={DEFAULT_UNATTENDED_SENTINEL}>
                    {t("settings.permScope.target.defaultUnattended")}
                  </SelectItem>
                  {allAutomations.map((automation) => (
                    <SelectItem key={automation.id} value={automation.id}>
                      {automation.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
        </SettingRow>
        <PermissionScopeDecisionBody
          resolution={resolution}
          canRefetch={canRefetch}
          isFetching={isFetching}
          onRefetch={handleRefetch}
          testIdPrefix="permission-scope"
        />
      </SettingsSection>
      <SettingsSection
        testId="permission-scope-table"
        title={t("settings.permScope.table.title")}
        description={t("settings.permScope.table.desc")}
      >
        {scopeTableRows.map((row) => (
          <SettingRow key={row.key} label={t(row.label)} help={t(row.help)}>
            <Badge tone={row.tone} data-testid={`permission-scope-row-${row.key}`}>
              {t(row.scopeLabel)}
            </Badge>
          </SettingRow>
        ))}
      </SettingsSection>
    </>
  );
}

export function ProjectPermissionScopeSummary({ project }: { project: Project }) {
  const { settings } = useSettings();
  const { snapshotQuery, serverSwitching, disconnected, snapshotStatus } = usePermissionSnapshot();
  const runnerProviders = snapshotQuery.data?.runner.providers ?? EMPTY_PROVIDERS;
  const executionMatrix = snapshotQuery.data?.executionMatrix;

  const { input, scopeRevision } = useMemo(() => {
    const provider = pickPolicyEvaluationProvider({
      explicitProvider: project.defaultProvider,
      settings,
      runnerProviders,
      executionMatrix,
    });
    return {
      input: provider
        ? ({
            provider,
            surface: "session",
            role: "agent",
            projectId: project.id,
          } satisfies PolicyEvaluateInput)
        : null,
      scopeRevision: [
        settings.autonomy.ownerCap,
        settings.autonomy.default,
        settings.providers.disabled.join(","),
        settings.providers.agent.provider,
        settings.providers.agent.model,
        project.defaultModel,
        project.id,
        project.autonomy ?? "inherit",
        project.defaultProvider ?? "",
      ].join("|"),
    };
  }, [
    project.id,
    project.autonomy,
    project.defaultProvider,
    project.defaultModel,
    settings,
    runnerProviders,
    executionMatrix,
  ]);

  const scopeQuery = usePolicyAutonomyScope({
    input,
    hasTarget: true,
    scopeRevision,
    snapshotStatus,
  });

  const canRetrySnapshot = !disconnected && !serverSwitching && snapshotStatus !== "ready";

  return (
    <PermissionScopeDecisionBody
      compact
      resolution={scopeQuery.resolution}
      canRefetch={scopeQuery.canRefetch || canRetrySnapshot}
      isFetching={scopeQuery.isFetching || (!snapshotQuery.data && snapshotQuery.isFetching)}
      onRefetch={() => {
        if (snapshotStatus !== "ready") {
          if (!disconnected && !serverSwitching) {
            void snapshotQuery.refetch();
          }
          return;
        }
        scopeQuery.refetch();
      }}
      testIdPrefix="project-permission-scope"
    />
  );
}
