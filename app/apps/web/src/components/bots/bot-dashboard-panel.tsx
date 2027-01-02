import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { useConnectionStore } from "@/stores/connection";
import { ToneBadge, type ToneKey } from "./bot-design-tokens";
import {
  addBotDashboardDecision,
  applyBotDashboardStarterDraft,
  type BotDashboardDecisionBlockReason,
  BotDashboardMemoryError,
  confirmBotDashboard,
  confirmBotDashboardDecision,
  deleteBotDashboard,
  fetchBotDashboard,
  fetchBotDashboardDiagnostics,
  previewBotDashboard,
  recordBotDashboardMetrics,
  restoreBotDashboard,
  revokeBotDashboard,
} from "./dashboard-memory-api";
import type {
  BotDashboard,
  BotDashboardDecision,
  BotDashboardDiagnostics,
  BotDashboardMetric,
} from "./dashboard-memory-schemas";

export interface BotDashboardPanelProps {
  readonly botId: string;
  readonly readOnly?: boolean;
  readonly currentDraft?: string;
  readonly onApplyStarterDraft?: (nextDraft: string) => void;
}

function botDashboardQueryKey(botId: string) {
  return ["bot-dashboard", botId] as const;
}

function formatMetricValue(metric: BotDashboardMetric): string {
  if (metric.value === null || metric.valueState === "unknown") {
    return "—";
  }
  const formatted = metric.isZero ? "0" : String(metric.value);
  return metric.unit ? `${formatted} ${metric.unit}` : formatted;
}

const DECISION_BLOCK_MESSAGE_KEYS: Record<BotDashboardDecisionBlockReason, MessageKey> = {
  deleted: "bots.dashboard.decisionDeleted",
  missing: "bots.dashboard.decisionMissing",
  ambiguous: "bots.dashboard.decisionAmbiguous",
  status_changed: "bots.dashboard.decisionStatusChanged",
  content_changed: "bots.dashboard.decisionContentChanged",
};

function decisionStatusBadge(
  status: BotDashboardDecision["status"],
  t: (key: MessageKey) => string,
): { tone: ToneKey; label: string } {
  if (status === "resolved") {
    return { tone: "done", label: t("bots.dashboard.decisionResolved") };
  }
  if (status === "dismissed") {
    return { tone: "idle", label: t("bots.dashboard.decisionDismissed") };
  }
  if (status === "open") {
    return { tone: "needs", label: t("bots.dashboard.decisionOpen") };
  }
  return { tone: "idle", label: t("bots.dashboard.decisionUnknown") };
}

export function BotDashboardPanel({
  botId,
  readOnly = false,
  currentDraft = "",
  onApplyStarterDraft,
}: BotDashboardPanelProps) {
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const effectiveReadOnly = readOnly || viewOnly;
  const queryClient = useQueryClient();
  const [goalInput, setGoalInput] = useState("");
  const [milestoneTitleInput, setMilestoneTitleInput] = useState("");
  const [metricIdInput, setMetricIdInput] = useState("");
  const [metricLabelInput, setMetricLabelInput] = useState("");
  const [metricValueInput, setMetricValueInput] = useState("");
  const [metricUnitInput, setMetricUnitInput] = useState("");
  const [decisionTitleInput, setDecisionTitleInput] = useState("");
  const [decisionReasonInput, setDecisionReasonInput] = useState("");
  const [diagnostics, setDiagnostics] = useState<BotDashboardDiagnostics | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [revokedNotice, setRevokedNotice] = useState(false);
  const [confirmRevokeOpen, setConfirmRevokeOpen] = useState(false);
  const confirmReqRef = useRef<{ previewSha256: string; requestId: string } | null>(null);
  const decisionConfirmInFlightRef = useRef(false);

  const queryKey = botDashboardQueryKey(botId);

  const dashboardQuery = useQuery({
    queryKey,
    queryFn: ({ signal }) => fetchBotDashboard(botId, signal),
    enabled: Boolean(botId) && !revokedNotice,
    retry: false,
  });

  const handleDashboardError = (error: unknown) => {
    if (error instanceof BotDashboardMemoryError && error.isRevoked) {
      setRevokedNotice(true);
      queryClient.removeQueries({ queryKey });
      setDiagnostics(null);
      setStatusMessage(t("bots.dashboard.revoked"));
      return;
    }
    if (error instanceof BotDashboardMemoryError && error.code === "decision_limit") {
      setStatusMessage(t("bots.dashboard.decisionsFull"));
      return;
    }
    if (
      error instanceof BotDashboardMemoryError &&
      error.status === 409 &&
      error.code === "dashboard_decisions_conflict"
    ) {
      setStatusMessage(t("bots.dashboard.decisionConflict"));
      void queryClient.invalidateQueries({ queryKey });
      return;
    }
    setStatusMessage(error instanceof Error ? error.message : String(error));
  };

  const invalidate = async () => {
    await queryClient.invalidateQueries({ queryKey });
  };

  const starterMutation = useMutation({
    mutationFn: (questionId: string) =>
      applyBotDashboardStarterDraft(botId, {
        questionId,
        currentDraft,
        mode: "append",
        explicitReplace: false,
      }),
    onSuccess: (res) => {
      onApplyStarterDraft?.(res.draft);
      setStatusMessage(res.draft);
    },
    onError: handleDashboardError,
  });

  const previewMutation = useMutation({
    mutationFn: () => {
      const trimmedGoal = goalInput.trim();
      const trimmedMilestone = milestoneTitleInput.trim();
      if (!trimmedMilestone) {
        throw new Error(t("bots.dashboard.milestoneRequired"));
      }
      return previewBotDashboard(botId, {
        goal: trimmedGoal,
        milestones: [{ title: trimmedMilestone, status: "planned" }],
      });
    },
    onSuccess: async () => {
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const confirmMutation = useMutation({
    mutationFn: (
      dashboard: Extract<BotDashboard, { state: "empty" | "preview" | "confirmed" }>,
    ) => {
      const preview = dashboard.preview;
      if (!preview) {
        throw new Error("No preview available to confirm");
      }
      if (confirmReqRef.current?.previewSha256 !== preview.previewSha256) {
        confirmReqRef.current = {
          previewSha256: preview.previewSha256,
          requestId: crypto.randomUUID(),
        };
      }
      return confirmBotDashboard(botId, {
        confirm: true,
        previewSha256: preview.previewSha256,
        requestId: confirmReqRef.current.requestId,
        milestones: preview.milestones.map((m) => ({
          milestoneId: m.milestoneId,
          title: m.title,
          status: m.status,
        })),
      });
    },
    onSuccess: async () => {
      confirmReqRef.current = null;
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const metricsMutation = useMutation({
    mutationFn: () => {
      const id = metricIdInput.trim();
      const rawVal = metricValueInput.trim();
      let parsedVal: number | null = null;
      if (rawVal !== "") {
        const numeric = Number(rawVal);
        if (!Number.isFinite(numeric)) {
          throw new Error("Metric value must be a valid number");
        }
        parsedVal = numeric;
      }
      return recordBotDashboardMetrics(botId, {
        metrics: [
          {
            metricId: id,
            label: metricLabelInput.trim() || id,
            value: parsedVal,
            unit: metricUnitInput.trim(),
          },
        ],
      });
    },
    onSuccess: async () => {
      setMetricIdInput("");
      setMetricLabelInput("");
      setMetricValueInput("");
      setMetricUnitInput("");
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const decisionsMutation = useMutation({
    mutationFn: () =>
      addBotDashboardDecision(botId, {
        title: decisionTitleInput.trim(),
        reason: decisionReasonInput.trim() || undefined,
      }),
    onSuccess: async () => {
      setDecisionTitleInput("");
      setDecisionReasonInput("");
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const confirmDecisionMutation = useMutation({
    mutationFn: async (item: BotDashboardDecision) => {
      try {
        return await confirmBotDashboardDecision(botId, item);
      } finally {
        decisionConfirmInFlightRef.current = false;
      }
    },
    onSuccess: async (result) => {
      if (result.status === "blocked") {
        queryClient.setQueryData(queryKey, result.latest);
        setStatusMessage(t(DECISION_BLOCK_MESSAGE_KEYS[result.reason]));
        return;
      }
      queryClient.setQueryData<BotDashboard>(queryKey, (prev) =>
        prev && prev.state !== "deleted"
          ? {
              ...prev,
              decisionItems: result.response.decisionItems,
              ...(result.response.decisionsVersion !== undefined
                ? { decisionsVersion: result.response.decisionsVersion }
                : {}),
            }
          : prev,
      );
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const deleteMutation = useMutation({
    mutationFn: () => deleteBotDashboard(botId),
    onSuccess: async () => {
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const restoreMutation = useMutation({
    mutationFn: () => restoreBotDashboard(botId),
    onSuccess: async () => {
      setStatusMessage(null);
      await invalidate();
    },
    onError: handleDashboardError,
  });

  const revokeMutation = useMutation({
    mutationFn: () => revokeBotDashboard(botId),
    onSuccess: () => {
      setConfirmRevokeOpen(false);
      setRevokedNotice(true);
      queryClient.removeQueries({ queryKey });
      setDiagnostics(null);
      setStatusMessage(t("bots.dashboard.revoked"));
    },
    onError: handleDashboardError,
  });

  const diagnosticsMutation = useMutation({
    mutationFn: () => fetchBotDashboardDiagnostics(botId),
    onSuccess: (diag) => {
      setDiagnostics(diag);
      setStatusMessage(null);
    },
    onError: handleDashboardError,
  });

  const queryError = dashboardQuery.error;
  const isRevoked =
    revokedNotice || (queryError instanceof BotDashboardMemoryError && queryError.isRevoked);
  const dashboard = isRevoked ? undefined : dashboardQuery.data;
  const busy =
    starterMutation.isPending ||
    previewMutation.isPending ||
    confirmMutation.isPending ||
    metricsMutation.isPending ||
    decisionsMutation.isPending ||
    confirmDecisionMutation.isPending ||
    deleteMutation.isPending ||
    restoreMutation.isPending ||
    revokeMutation.isPending;

  const handleConfirmDecision = (item: BotDashboardDecision) => {
    if (busy || effectiveReadOnly || decisionConfirmInFlightRef.current) return;
    decisionConfirmInFlightRef.current = true;
    confirmDecisionMutation.mutate(item);
  };

  return (
    <details
      open
      data-testid="inspector-disclosure-dashboard"
      className="rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-2xs font-semibold text-foreground">
        <span>{t("bots.dashboard.title")}</span>
        <span
          data-testid="bot-dashboard-state"
          className="font-mono text-3xs text-muted-foreground"
        >
          {isRevoked ? "revoked" : (dashboard?.state ?? "loading")}
        </span>
      </summary>

      <div className="mt-2.5 flex flex-col gap-2.5 text-xs">
        {statusMessage && (
          <p
            role="status"
            data-testid="bot-dashboard-status"
            className="rounded-md border border-[var(--line)] bg-[var(--s1)] px-2.5 py-1.5 text-2xs text-foreground"
          >
            {statusMessage}
          </p>
        )}

        {isRevoked ? (
          <p data-testid="bot-dashboard-revoked" className="text-muted-foreground">
            {t("bots.dashboard.revoked")}
          </p>
        ) : queryError ? (
          <p role="alert" data-testid="bot-dashboard-error" className="text-[var(--failed)]">
            {queryError instanceof Error ? queryError.message : String(queryError)}
          </p>
        ) : !dashboard ? (
          <p className="text-muted-foreground">{t("bots.dashboard.loading")}</p>
        ) : dashboard.state === "deleted" ? (
          <div data-testid="bot-dashboard-deleted" className="space-y-2">
            <p className="text-muted-foreground">{t("bots.dashboard.deleted")}</p>
            {!effectiveReadOnly && (
              <div className="flex flex-wrap gap-1.5">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="bot-dashboard-restore-btn"
                  disabled={busy}
                  onClick={() => restoreMutation.mutate()}
                >
                  {t("bots.dashboard.restore")}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="danger"
                  data-testid="bot-dashboard-revoke-btn"
                  disabled={busy}
                  onClick={() => setConfirmRevokeOpen(true)}
                >
                  {t("bots.dashboard.revoke")}
                </Button>
              </div>
            )}
            {!effectiveReadOnly && confirmRevokeOpen && (
              <div
                data-testid="bot-dashboard-revoke-confirm-box"
                className="space-y-1.5 rounded-md border border-[var(--failed)]/40 bg-[var(--s1)] p-2"
              >
                <p className="text-2xs text-foreground">
                  {t("bots.dashboard.revokeConfirmPrompt")}
                </p>
                <div className="flex flex-wrap gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="danger"
                    data-testid="bot-dashboard-revoke-confirm-btn"
                    disabled={busy}
                    onClick={() => revokeMutation.mutate()}
                  >
                    {t("bots.dashboard.revokeConfirmAction")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid="bot-dashboard-revoke-cancel-btn"
                    disabled={busy}
                    onClick={() => setConfirmRevokeOpen(false)}
                  >
                    {t("bots.dashboard.cancel")}
                  </Button>
                </div>
              </div>
            )}
          </div>
        ) : (
          <div className="space-y-3" data-testid={`bot-dashboard-view-${dashboard.state}`}>
            {dashboard.state === "empty" && (
              <p data-testid="bot-dashboard-empty" className="text-muted-foreground">
                {t("bots.dashboard.empty")}
              </p>
            )}

            {dashboard.goal && (
              <div className="rounded-md border border-[var(--line)] bg-[var(--s1)] p-2">
                <div className="text-3xs font-semibold text-muted-foreground uppercase">
                  {t("bots.dashboard.goalLabel")}
                </div>
                <div data-testid="bot-dashboard-goal" className="font-medium text-foreground">
                  {dashboard.goal}
                </div>
                <div className="mt-1 font-mono text-3xs text-muted-foreground">
                  v{dashboard.confirmedVersion} · {dashboard.freshness}
                  {dashboard.stale ? " (stale)" : ""}
                </div>
              </div>
            )}

            {dashboard.starterQuestions.length > 0 && (
              <div className="flex flex-wrap gap-1.5" data-testid="bot-dashboard-starters">
                {dashboard.starterQuestions.map((q) => (
                  <Button
                    key={q.questionId}
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid={`bot-dashboard-starter-${q.questionId}`}
                    disabled={busy || effectiveReadOnly}
                    onClick={() => starterMutation.mutate(q.questionId)}
                  >
                    {q.label}
                  </Button>
                ))}
              </div>
            )}

            {dashboard.preview && (
              <div
                data-testid="bot-dashboard-preview-box"
                className="space-y-1.5 rounded-md border border-[var(--needs)]/40 bg-[var(--s1)] p-2.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold text-foreground">
                    {t("bots.dashboard.previewLabel")}
                  </span>
                  <span className="font-mono text-3xs text-muted-foreground">
                    {dashboard.preview.previewSha256.slice(0, 12)}
                  </span>
                </div>
                <p className="text-foreground">{dashboard.preview.goal}</p>
                {dashboard.preview.milestones.length > 0 && (
                  <ul className="space-y-1">
                    {dashboard.preview.milestones.map((m) => (
                      <li key={m.milestoneId} className="text-2xs text-muted-foreground">
                        {m.title} ({m.status})
                      </li>
                    ))}
                  </ul>
                )}
                {!effectiveReadOnly && (
                  <Button
                    type="button"
                    size="sm"
                    data-testid="bot-dashboard-confirm-btn"
                    disabled={busy}
                    onClick={() => confirmMutation.mutate(dashboard)}
                  >
                    {t("bots.dashboard.confirm")}
                  </Button>
                )}
              </div>
            )}

            {!effectiveReadOnly && (
              <form
                data-testid="bot-dashboard-preview-form"
                className="space-y-1.5 rounded-md border border-[var(--line)] bg-[var(--s1)] p-2"
                onSubmit={(event) => {
                  event.preventDefault();
                  if (!goalInput.trim() || !milestoneTitleInput.trim()) return;
                  previewMutation.mutate();
                }}
              >
                <Input
                  aria-label="Dashboard goal"
                  data-testid="bot-dashboard-goal-input"
                  placeholder="Goal"
                  value={goalInput}
                  onChange={(e) => setGoalInput(e.target.value)}
                  disabled={busy}
                />
                <Input
                  required
                  aria-label={t("bots.dashboard.milestoneLabel")}
                  data-testid="bot-dashboard-milestone-input"
                  placeholder={t("bots.dashboard.milestonePlaceholder")}
                  value={milestoneTitleInput}
                  onChange={(e) => setMilestoneTitleInput(e.target.value)}
                  disabled={busy}
                />
                {goalInput.trim() && !milestoneTitleInput.trim() ? (
                  <p
                    data-testid="bot-dashboard-milestone-hint"
                    className="text-2xs text-muted-foreground"
                  >
                    {t("bots.dashboard.milestoneRequired")}
                  </p>
                ) : null}
                <Button
                  type="submit"
                  size="sm"
                  variant="outline"
                  data-testid="bot-dashboard-preview-btn"
                  disabled={busy || !goalInput.trim() || !milestoneTitleInput.trim()}
                >
                  {t("bots.dashboard.preview")}
                </Button>
              </form>
            )}

            <div className="space-y-1.5" data-testid="bot-dashboard-metrics-section">
              <div className="font-semibold text-foreground">{t("bots.dashboard.metrics")}</div>
              {dashboard.metrics.length > 0 && (
                <ul className="space-y-1">
                  {dashboard.metrics.map((metric) => (
                    <li
                      key={metric.metricId}
                      data-testid={`bot-dashboard-metric-${metric.metricId}`}
                      className="flex items-center justify-between gap-2 rounded border border-[var(--line)] bg-[var(--s1)] px-2 py-1"
                    >
                      <span className="truncate text-foreground">{metric.label}</span>
                      <span className="font-mono text-2xs tabular-nums text-foreground">
                        {formatMetricValue(metric)} · {metric.valueState}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
              {!effectiveReadOnly && (
                <form
                  data-testid="bot-dashboard-metric-form"
                  className="grid grid-cols-2 gap-1.5"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (!metricIdInput.trim()) return;
                    metricsMutation.mutate();
                  }}
                >
                  <Input
                    aria-label="Metric ID"
                    data-testid="bot-dashboard-metric-id-input"
                    placeholder="metricId"
                    value={metricIdInput}
                    onChange={(e) => setMetricIdInput(e.target.value)}
                    disabled={busy}
                  />
                  <Input
                    aria-label="Metric value"
                    data-testid="bot-dashboard-metric-value-input"
                    placeholder="value (blank=null)"
                    value={metricValueInput}
                    onChange={(e) => setMetricValueInput(e.target.value)}
                    disabled={busy}
                  />
                  <Input
                    aria-label="Metric label"
                    data-testid="bot-dashboard-metric-label-input"
                    placeholder="label"
                    value={metricLabelInput}
                    onChange={(e) => setMetricLabelInput(e.target.value)}
                    disabled={busy}
                  />
                  <Input
                    aria-label="Metric unit"
                    data-testid="bot-dashboard-metric-unit-input"
                    placeholder="unit"
                    value={metricUnitInput}
                    onChange={(e) => setMetricUnitInput(e.target.value)}
                    disabled={busy}
                  />
                  <Button
                    type="submit"
                    size="sm"
                    variant="outline"
                    className="col-span-2"
                    data-testid="bot-dashboard-metric-submit-btn"
                    disabled={busy || !metricIdInput.trim()}
                  >
                    {t("bots.dashboard.addMetric")}
                  </Button>
                </form>
              )}
            </div>

            <div className="space-y-1.5" data-testid="bot-dashboard-decisions-section">
              <div className="font-semibold text-foreground">{t("bots.dashboard.decisions")}</div>
              {dashboard.decisionItems.length > 0 && (
                <ul className="space-y-1">
                  {dashboard.decisionItems.map((item) => {
                    const statusBadge = decisionStatusBadge(item.status, t);
                    const invisibleCount = countInvisibleControlChars([item.title, item.reason]);
                    return (
                      <li
                        key={item.itemId}
                        data-testid={`bot-dashboard-decision-${item.itemId}`}
                        className="rounded border border-[var(--line)] bg-[var(--s1)] px-2 py-1"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="min-w-0 flex-1 font-medium text-foreground [overflow-wrap:anywhere]">
                            {formatVisibleApprovalText(item.title)}
                          </span>
                          {item.status === "open" && !effectiveReadOnly ? (
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              data-testid={`bot-dashboard-decision-confirm-${item.itemId}`}
                              disabled={busy}
                              onClick={() => handleConfirmDecision(item)}
                            >
                              {t("bots.dashboard.decisionConfirm")}
                            </Button>
                          ) : (
                            <ToneBadge
                              tone={statusBadge.tone}
                              testId={`bot-dashboard-decision-status-${item.itemId}`}
                            >
                              {statusBadge.label}
                            </ToneBadge>
                          )}
                        </div>
                        {item.reason && (
                          <p className="text-2xs text-muted-foreground [overflow-wrap:anywhere]">
                            {formatVisibleApprovalText(item.reason)}
                          </p>
                        )}
                        <InvisibleCharsWarning
                          count={invisibleCount}
                          compact
                          testId={`bot-dashboard-decision-invisible-chars-warning-${item.itemId}`}
                          className="mt-1"
                        />
                      </li>
                    );
                  })}
                </ul>
              )}
              {!effectiveReadOnly && (
                <form
                  data-testid="bot-dashboard-decision-form"
                  className="space-y-1.5"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (!decisionTitleInput.trim()) return;
                    decisionsMutation.mutate();
                  }}
                >
                  <Input
                    aria-label="Decision title"
                    data-testid="bot-dashboard-decision-title-input"
                    placeholder="Decision title"
                    value={decisionTitleInput}
                    onChange={(e) => setDecisionTitleInput(e.target.value)}
                    disabled={busy}
                  />
                  <Input
                    aria-label="Decision reason"
                    data-testid="bot-dashboard-decision-reason-input"
                    placeholder="Reason (optional)"
                    value={decisionReasonInput}
                    onChange={(e) => setDecisionReasonInput(e.target.value)}
                    disabled={busy}
                  />
                  <Button
                    type="submit"
                    size="sm"
                    variant="outline"
                    data-testid="bot-dashboard-decision-submit-btn"
                    disabled={busy || !decisionTitleInput.trim()}
                  >
                    {t("bots.dashboard.addDecision")}
                  </Button>
                </form>
              )}
            </div>

            <div className="flex flex-wrap gap-1.5 pt-1">
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="bot-dashboard-diagnostics-btn"
                disabled={diagnosticsMutation.isPending}
                onClick={() => diagnosticsMutation.mutate()}
              >
                {t("bots.dashboard.diagnostics")}
              </Button>
              {!effectiveReadOnly && dashboard.state !== "empty" && (
                <>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid="bot-dashboard-delete-btn"
                    disabled={busy}
                    onClick={() => deleteMutation.mutate()}
                  >
                    {t("bots.dashboard.delete")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="danger"
                    data-testid="bot-dashboard-revoke-btn"
                    disabled={busy}
                    onClick={() => setConfirmRevokeOpen(true)}
                  >
                    {t("bots.dashboard.revoke")}
                  </Button>
                </>
              )}
            </div>

            {!effectiveReadOnly && confirmRevokeOpen && (
              <div
                data-testid="bot-dashboard-revoke-confirm-box"
                className="space-y-1.5 rounded-md border border-[var(--failed)]/40 bg-[var(--s1)] p-2"
              >
                <p className="text-2xs text-foreground">
                  {t("bots.dashboard.revokeConfirmPrompt")}
                </p>
                <div className="flex flex-wrap gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="danger"
                    data-testid="bot-dashboard-revoke-confirm-btn"
                    disabled={busy}
                    onClick={() => revokeMutation.mutate()}
                  >
                    {t("bots.dashboard.revokeConfirmAction")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid="bot-dashboard-revoke-cancel-btn"
                    disabled={busy}
                    onClick={() => setConfirmRevokeOpen(false)}
                  >
                    {t("bots.dashboard.cancel")}
                  </Button>
                </div>
              </div>
            )}

            {diagnostics && (
              <div
                data-testid="bot-dashboard-diagnostics-panel"
                className="rounded border border-[var(--line)] bg-[var(--s1)] p-2 font-mono text-3xs text-muted-foreground"
              >
                state={diagnostics.state} · v{diagnostics.confirmedVersion} ·{" "}
                {diagnostics.freshness} · redacted={String(diagnostics.secretsRedacted)}
              </div>
            )}
          </div>
        )}
      </div>
    </details>
  );
}
