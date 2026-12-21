import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import {
  canExecutePersonalAction,
  canReconcilePersonalAction,
  executePersonalAction,
  getPersonalAction,
  getPersonalActionAudit,
  listPersonalActions,
  matchesBoundDecision,
  type PersonalAction,
  type PersonalActionAuditEntry,
  reconcilePersonalAction,
} from "./personal-actions-api";

const personalActionsQueryKey = ["personal-connections", "actions"] as const;

export function PersonalActionsPanel() {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const actionCapAvailable = isCapabilityAvailable(capabilities, "personal_assist.action");

  const [selectedActionId, setSelectedActionId] = useState<string | null>(null);
  const [providerResultId, setProviderResultId] = useState("");
  const [auditEntries, setAuditEntries] = useState<PersonalActionAuditEntry[] | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const actionsQuery = useQuery({
    queryKey: personalActionsQueryKey,
    queryFn: ({ signal }) => listPersonalActions(signal),
    enabled: actionCapAvailable,
    retry: false,
  });

  const actions = actionsQuery.data ?? [];
  const selectedAction: PersonalAction | null =
    actions.find((a) => a.actionId === selectedActionId) ?? actions[0] ?? null;
  const resolvedActionId = selectedAction?.actionId ?? null;
  const activeActionIdRef = useRef<string | null>(resolvedActionId);
  activeActionIdRef.current = resolvedActionId;

  const [prevResolvedActionId, setPrevResolvedActionId] = useState<string | null>(resolvedActionId);
  if (prevResolvedActionId !== resolvedActionId) {
    setPrevResolvedActionId(resolvedActionId);
    setProviderResultId("");
    setAuditEntries(null);
  }

  const invalidate = async () => {
    await queryClient.invalidateQueries({ queryKey: personalActionsQueryKey });
  };

  const executeMutation = useMutation({
    mutationFn: async (action: PersonalAction) => {
      if (!canExecutePersonalAction(action) || !action.approvalId) {
        throw new Error("Action is not approved for execution");
      }
      const expected = {
        approvalId: action.approvalId,
        canonicalPayloadSha256: action.canonicalPayloadSha256,
        permissionVersion: action.permissionVersion,
        effectId: action.effectId,
      };
      const latest = await getPersonalAction(action.actionId);
      if (!canExecutePersonalAction(latest) || !matchesBoundDecision(latest, expected)) {
        await invalidate();
        throw new Error(t("personal.actions.staleMismatch"));
      }
      return executePersonalAction(action.actionId, expected);
    },
    onSuccess: async ({ status, result }) => {
      setStatusMessage(
        `${result.state} (${result.outcomeCode ?? (result.ok ? "ok" : `http_${status}`)})`,
      );
      await invalidate();
    },
    onError: (err) => setStatusMessage(err instanceof Error ? err.message : String(err)),
  });

  const reconcileMutation = useMutation({
    mutationFn: async (action: PersonalAction) => {
      if (!canReconcilePersonalAction(action)) {
        throw new Error("Action does not require reconciliation");
      }
      const trimmed = providerResultId.trim();
      return reconcilePersonalAction(action.actionId, trimmed ? { providerResultId: trimmed } : {});
    },
    onSuccess: async ({ status, result }) => {
      setProviderResultId("");
      setStatusMessage(
        `${result.state} (${result.outcomeCode ?? (result.reconciled ? "reconciled" : `http_${status}`)})`,
      );
      await invalidate();
    },
    onError: (err) => setStatusMessage(err instanceof Error ? err.message : String(err)),
  });

  const auditMutation = useMutation({
    mutationFn: (actionId: string) => getPersonalActionAudit(actionId),
    onSuccess: (entries, actionId) => {
      if (activeActionIdRef.current !== actionId) return;
      setAuditEntries(entries);
      setStatusMessage(null);
    },
    onError: (err, actionId) => {
      if (activeActionIdRef.current !== actionId) return;
      setStatusMessage(err instanceof Error ? err.message : String(err));
    },
  });

  if (!actionCapAvailable) {
    return (
      <section
        data-testid="personal-actions-unavailable"
        className="rounded-lg border border-line bg-sunk p-3 text-xs text-muted-foreground"
      >
        {t("personal.actions.unavailable")}
      </section>
    );
  }

  const busy = executeMutation.isPending || reconcileMutation.isPending || auditMutation.isPending;

  return (
    <section
      data-testid="personal-actions-panel"
      className="flex min-w-0 flex-col gap-3 rounded-lg border border-line bg-sunk p-3.5 text-xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="font-semibold text-foreground">{t("personal.actions.title")}</h3>
        <Button
          type="button"
          size="sm"
          variant="outline"
          data-testid="personal-actions-refresh-btn"
          disabled={actionsQuery.isFetching}
          onClick={() => void actionsQuery.refetch()}
        >
          {t("personal.actions.refresh")}
        </Button>
      </div>

      {statusMessage && (
        <p
          role="status"
          data-testid="personal-actions-status"
          className="rounded border border-line bg-s1 px-2.5 py-1.5 text-foreground"
        >
          {statusMessage}
        </p>
      )}

      {actionsQuery.error ? (
        <p role="alert" data-testid="personal-actions-error" className="text-[var(--failed)]">
          {actionsQuery.error instanceof Error
            ? actionsQuery.error.message
            : String(actionsQuery.error)}
        </p>
      ) : actions.length === 0 ? (
        <p data-testid="personal-actions-empty" className="text-muted-foreground">
          {t("personal.actions.empty")}
        </p>
      ) : (
        <div className="space-y-2.5">
          <ul data-testid="personal-actions-list" className="space-y-1.5">
            {actions.map((action) => {
              const active = selectedAction?.actionId === action.actionId;
              return (
                <li key={action.actionId}>
                  <button
                    type="button"
                    data-testid={`personal-action-row-${action.actionId}`}
                    aria-current={active ? "true" : undefined}
                    onClick={() => {
                      setSelectedActionId(action.actionId);
                      setProviderResultId("");
                      setAuditEntries(null);
                      setStatusMessage(null);
                    }}
                    className={`flex w-full items-center justify-between gap-2 rounded-md border px-2.5 py-2 text-left ${
                      active ? "border-primary bg-s1" : "border-line bg-s1/60"
                    }`}
                  >
                    <span className="truncate font-medium text-foreground">
                      {action.actionKind} · {action.targetRef}
                    </span>
                    <span className="shrink-0 font-mono text-3xs text-muted-foreground">
                      {action.state}
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>

          {selectedAction && (
            <div
              data-testid="personal-action-detail"
              className="space-y-2 rounded-md border border-line bg-s1 p-3"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-mono text-2xs font-semibold text-foreground">
                  {selectedAction.actionId}
                </span>
                <span
                  data-testid="personal-action-state"
                  className="font-mono text-3xs text-muted-foreground"
                >
                  {selectedAction.state}
                </span>
              </div>
              <div className="font-mono text-3xs text-muted-foreground">
                effect={selectedAction.effectId} · perm=v{selectedAction.permissionVersion}
                {selectedAction.outcomeCode ? ` · outcome=${selectedAction.outcomeCode}` : ""}
              </div>

              {canExecutePersonalAction(selectedAction) && (
                <Button
                  type="button"
                  size="sm"
                  data-testid="personal-action-execute-btn"
                  disabled={busy}
                  onClick={() => executeMutation.mutate(selectedAction)}
                >
                  {t("personal.actions.execute")}
                </Button>
              )}

              {canReconcilePersonalAction(selectedAction) && (
                <form
                  data-testid="personal-action-reconcile-form"
                  className="flex flex-wrap items-center gap-2"
                  onSubmit={(event) => {
                    event.preventDefault();
                    reconcileMutation.mutate(selectedAction);
                  }}
                >
                  <Input
                    aria-label={t("personal.actions.providerResultId")}
                    data-testid="personal-action-provider-result-input"
                    placeholder={t("personal.actions.providerResultId")}
                    value={providerResultId}
                    onChange={(e) => setProviderResultId(e.target.value)}
                    disabled={busy}
                    className="min-w-0 flex-1"
                  />
                  <Button
                    type="submit"
                    size="sm"
                    variant="outline"
                    data-testid="personal-action-reconcile-btn"
                    disabled={busy}
                  >
                    {t("personal.actions.reconcile")}
                  </Button>
                </form>
              )}

              <div>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="personal-action-audit-btn"
                  disabled={busy}
                  onClick={() => auditMutation.mutate(selectedAction.actionId)}
                >
                  {t("personal.actions.audit")}
                </Button>
              </div>

              {auditEntries && (
                <ul
                  data-testid="personal-action-audit-list"
                  className="divide-y divide-line rounded border border-line bg-sunk"
                >
                  {auditEntries.length === 0 ? (
                    <li className="p-2 text-muted-foreground">
                      {t("personal.actions.auditEmpty")}
                    </li>
                  ) : (
                    auditEntries.map((entry) => (
                      <li key={entry.auditId} className="p-2 font-mono text-3xs">
                        <div className="text-foreground">
                          {entry.eventKind} · {entry.outcome} ({entry.outcomeCode})
                        </div>
                        <div className="text-muted-foreground">
                          {entry.actor} · {entry.deviceId}
                        </div>
                      </li>
                    ))
                  )}
                </ul>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
