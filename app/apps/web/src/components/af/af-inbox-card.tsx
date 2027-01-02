import {
  AfActionChoice,
  type AfAttachRetryCleared,
  afActionChoiceKey,
  type InboxItem,
  isKnownInboxItemKind,
  type Snapshot,
} from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check,
  CheckCircle2,
  GitPullRequest,
  HelpCircle,
  RefreshCw,
  ShieldAlert,
  XCircle,
} from "lucide-react";
import type * as React from "react";
import { useState } from "react";
import { toast } from "sonner";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { AuthoritySummary } from "@/components/ui/authority";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import {
  extractAttachRetryTarget,
  formatAttachRetryCleared,
  formatAttachRetryError,
} from "./af-attach";
import { afPendingMessage } from "./af-feedback";
import { BEST_EFFORT_NOTICE, isBestEffortGrade, isBestEffortStdout } from "./af-scope-badge";
import { AfTextDecision } from "./af-text-decision";

function kindTone(kind: string): DsStatusTone {
  switch (kind) {
    case "pr_review":
      return "done";
    case "run_failed":
    case "attach_failed":
      return "failed";
    case "conflict":
    case "setup_change":
    case "cleanup_failed":
      return "refusal";
    case "message":
      return "idle";
    default:
      return "needs";
  }
}

export function AfInboxCard({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [busy, setBusy] = useState(false);
  const [bestEffortNotice, setBestEffortNotice] = useState(false);
  const [attachRetryCleared, setAttachRetryCleared] = useState<AfAttachRetryCleared[] | null>(null);
  const [attachRetryError, setAttachRetryError] = useState<{
    title: string;
    description: string;
  } | null>(null);

  const afPayload = (item.resolution as unknown as { af?: Record<string, unknown> })?.af;
  const attachRetryTarget = extractAttachRetryTarget(item);
  const op = typeof afPayload?.op === "string" ? afPayload.op : null;
  const body = (afPayload?.body as Record<string, unknown>) ?? null;
  const action = (afPayload?.action as Record<string, unknown>) ?? null;
  const choices = Array.isArray(action?.choices) ? action.choices : [];
  const projectGrade =
    (item.projectId
      ? afState?.projects.find((p) => p.id === item.projectId)?.scope?.grade
      : undefined) ?? afState?.scope?.grade;
  const conflictFiles =
    item.kind === "conflict" && Array.isArray(afPayload?.overlappingPaths)
      ? afPayload.overlappingPaths.filter((f): f is string => typeof f === "string")
      : [];

  const handleAction = async (overrideBody?: Record<string, unknown>) => {
    if (!op || !body) return false;
    setBusy(true);
    try {
      const result = await client.afOp(op, overrideBody ?? body);
      if (result.code !== 4) {
        queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
          s
            ? {
                ...s,
                inbox: s.inbox.map((entry) =>
                  entry.id === item.id ? { ...entry, status: "resolved" } : entry,
                ),
              }
            : s,
        );
      }
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (
        (op === "abort" || op === "abort-run") &&
        (isBestEffortStdout(result.stdout) || isBestEffortGrade(projectGrade))
      ) {
        setBestEffortNotice(true);
        toast.warning(BEST_EFFORT_NOTICE);
      }
      if (result.code === 4) toast.info(afPendingMessage(op));
      else toast.success("처리가 완료되었습니다.");
      return true;
    } catch (err) {
      toast.error("처리 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
      return false;
    } finally {
      setBusy(false);
    }
  };

  const handleAttachRetry = async () => {
    if (!attachRetryTarget) return false;
    setBusy(true);
    setAttachRetryError(null);
    try {
      const result = await client.retryAfAttach(attachRetryTarget);
      setAttachRetryCleared(result.cleared);
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      const summary = formatAttachRetryCleared(result.cleared);
      if (result.cleared.length > 0) toast.success(summary);
      else toast.info(summary);
      return true;
    } catch (err) {
      const formatted = formatAttachRetryError(err);
      setAttachRetryCleared(null);
      setAttachRetryError(formatted);
      toast.error(formatted.title, { description: formatted.description });
      return false;
    } finally {
      setBusy(false);
    }
  };

  const runSummary =
    typeof body?.run_id === "string"
      ? body.run_id
      : typeof afPayload?.run === "string"
        ? afPayload.run
        : null;
  const cardSummary =
    typeof body?.card_id === "string"
      ? body.card_id
      : typeof afPayload?.cardKey === "string"
        ? afPayload.cardKey
        : null;

  const known = isKnownInboxItemKind(item.kind);
  const tone = known ? kindTone(item.kind) : "idle";
  const kindName = isKnownInboxItemKind(item.kind)
    ? t(`inbox.kindName.${item.kind}`)
    : t("inbox.badgeNotice");
  const summaryItems: KeyValueItem[] = [
    {
      key: "kind",
      label: t("inbox.afKind"),
      value: kindName,
    },
    ...(op
      ? [
          {
            key: "op",
            label: t("inbox.afAction"),
            value: (
              <span className="mono">
                {op}
                {typeof action?.op === "string" ? ` · ${action.op}` : ""}
              </span>
            ),
          },
        ]
      : []),
    ...(projectGrade
      ? [
          {
            key: "grade",
            label: t("inbox.afScope"),
            value: <span className="mono">{t("inbox.afScopeGrade", { grade: projectGrade })}</span>,
          },
        ]
      : []),
    ...(runSummary
      ? [{ key: "run", label: t("inbox.afRun"), value: <span className="mono">{runSummary}</span> }]
      : []),
    ...(cardSummary
      ? [
          {
            key: "card",
            label: t("inbox.afCard"),
            value: <span className="mono">{cardSummary}</span>,
          },
        ]
      : []),
  ];

  const actionLabelText = typeof action?.label === "string" ? action.label : null;
  const actionQuestionText =
    typeof action?.question === "string" && !item.body ? action.question : null;
  const choiceLabels = choices.flatMap((value) => {
    const parsed = AfActionChoice.safeParse(value);
    return parsed.success ? [parsed.data.label] : [];
  });
  const invisibleCount = countInvisibleControlChars([
    item.title,
    item.body,
    ...conflictFiles,
    op === "act" &&
    (action?.op === "approve" || action?.op === "spec_approve" || action?.op === "spec_confirm")
      ? actionLabelText
      : null,
    op === "act" && action?.op === "decide" && action.input === "text" ? actionQuestionText : null,
    ...(op === "act" && action?.op === "decide" && action.input !== "text" ? choiceLabels : []),
  ]);

  return (
    <div
      data-testid={`af-inbox-entry-${item.id}`}
      className={
        tone === "needs"
          ? "ds-amber-rim ds-card-enter space-y-3 rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))] p-4 transition-[transform,box-shadow] duration-[var(--dur-2)] ease-[var(--e-spring)] hover:-translate-y-px"
          : "ds-lift-1 ds-card-enter space-y-3 rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))] p-4 transition-[transform,box-shadow] duration-[var(--dur-2)] ease-[var(--e-spring)] hover:-translate-y-px hover:shadow-[var(--lift-2)]"
      }
      style={
        tone === "needs"
          ? undefined
          : {
              boxShadow: `inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--${tone}) 30%, var(--line, var(--border))), var(--lift-1)`,
            }
      }
    >
      <div className="flex flex-wrap items-center gap-2">
        <Badge tone={tone}>{kindName}</Badge>
        <h3 className="min-w-0 flex-1 text-sm font-semibold text-[var(--fg,var(--foreground))]">
          {formatVisibleApprovalText(item.title)}
        </h3>
        <span
          data-testid="af-readonly-badge"
          className="badge plain"
          style={{ "--tone": "var(--idle)" } as React.CSSProperties}
        >
          검증됨
        </span>
      </div>

      <InvisibleCharsWarning count={invisibleCount} testId="af-inbox-invisible-chars-warning" />

      <AuthoritySummary heading="Nara 검증 요약" items={summaryItems}>
        {conflictFiles.length > 0 && (
          <div
            data-testid="af-inbox-conflict-files"
            className="mt-2.5 flex flex-wrap gap-1.5 font-mono text-3xs"
          >
            {conflictFiles.map((file) => (
              <span
                key={file}
                className="chip"
                style={{ "--tone": "var(--refusal)" } as React.CSSProperties}
              >
                {formatVisibleApprovalText(file)}
              </span>
            ))}
          </div>
        )}
      </AuthoritySummary>

      {item.body && (
        <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
          <span className="bh">{t("inbox.afBotText")}</span>
          <p className="m-0 whitespace-pre-wrap break-words">
            {formatVisibleApprovalText(item.body)}
          </p>
        </div>
      )}

      {bestEffortNotice && (
        <div
          role="alert"
          data-testid="af-inbox-best-effort-notice"
          className="flex items-start gap-2 rounded-lg border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-3 py-2 text-xs text-[var(--needs,var(--status-waiting))]"
        >
          <ShieldAlert className="mt-0.5 size-4 shrink-0" />
          <span>{BEST_EFFORT_NOTICE}</span>
        </div>
      )}

      {attachRetryCleared !== null && (
        <div
          role="status"
          data-testid="af-attach-retry-result"
          data-cleared={attachRetryCleared.join(",")}
          className="rounded-lg border border-[color-mix(in_oklch,var(--done,var(--status-done))_40%,transparent)] bg-[color-mix(in_oklch,var(--done,var(--status-done))_10%,var(--s1,var(--card)))] px-3 py-2 text-xs text-[var(--done,var(--status-done))]"
        >
          {formatAttachRetryCleared(attachRetryCleared)}
        </div>
      )}

      {attachRetryError && (
        <div
          role="alert"
          data-testid="af-attach-retry-error"
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_40%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_10%,var(--s1,var(--card)))] px-3 py-2 text-xs text-[var(--failed,var(--status-failed))]"
        >
          <p className="m-0 font-medium">{attachRetryError.title}</p>
          {attachRetryError.description && (
            <p className="mt-0.5 mb-0 text-[var(--fg2,var(--muted-foreground))]">
              {attachRetryError.description}
            </p>
          )}
        </div>
      )}

      {((op && body) || attachRetryTarget) && (
        <div className="flex flex-wrap items-center gap-2 border-t border-[var(--line,var(--border))] pt-2.5">
          {attachRetryTarget && (
            <Button
              size="sm"
              disabled={busy}
              data-testid="af-inbox-attach-retry"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => void handleAttachRetry()}
            >
              <RefreshCw className="mr-1.5 size-3.5" />
              다시 붙이기
            </Button>
          )}

          {op === "act" && action?.op === "approve" && body && (
            <Button
              size="sm"
              disabled={busy}
              data-testid="af-inbox-approve"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => void handleAction()}
            >
              <Check className="mr-1.5 size-3.5" />
              {actionLabelText ? formatVisibleApprovalText(actionLabelText) : "승인"}
            </Button>
          )}

          {op === "act" &&
            (action?.op === "spec_approve" || action?.op === "spec_confirm") &&
            body && (
              <Button
                size="sm"
                disabled={busy}
                data-testid="af-inbox-spec-approve"
                className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                onClick={() => void handleAction()}
              >
                <CheckCircle2 className="mr-1.5 size-3.5" />
                {actionLabelText ? formatVisibleApprovalText(actionLabelText) : "규격 승인"}
              </Button>
            )}

          {op === "act" && action?.op === "decide" && action.input === "text" && body && (
            <AfTextDecision
              key={String(body.action_key)}
              question={actionQuestionText ? formatVisibleApprovalText(actionQuestionText) : "답변"}
              busy={busy}
              onAnswer={(text) => handleAction({ ...body, text })}
            />
          )}

          {op === "act" &&
            action?.op === "decide" &&
            action.input !== "text" &&
            choices.length > 0 &&
            body && (
              <div className="flex flex-wrap items-center gap-1.5">
                {choices.map((value, index) => {
                  const choice = AfActionChoice.safeParse(value);
                  if (!choice.success) return null;
                  const { label } = choice.data;
                  const choiceKey = afActionChoiceKey(choice.data);
                  return (
                    <Button
                      key={choiceKey}
                      size="sm"
                      variant="outline"
                      disabled={busy}
                      data-testid={`af-inbox-decide-${index}`}
                      onClick={() =>
                        void handleAction({
                          ...body,
                          choice: label,
                          choice_key: choiceKey,
                        })
                      }
                    >
                      <HelpCircle className="mr-1.5 size-3.5" />
                      {formatVisibleApprovalText(label)}
                    </Button>
                  );
                })}
              </div>
            )}

          {(op === "abort" || op === "abort-run") && body && (
            <Button
              size="sm"
              variant="destructive"
              disabled={busy}
              data-testid="af-inbox-abort"
              onClick={() => void handleAction()}
            >
              <XCircle className="mr-1.5 size-3.5" />
              작업 취소
            </Button>
          )}

          {op === "publish" && body && (
            <Button
              size="sm"
              disabled={busy}
              data-testid="af-inbox-publish"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => void handleAction()}
            >
              <GitPullRequest className="mr-1.5 size-3.5" />
              PR 만들기
            </Button>
          )}

          {op === "reconcile" && body && (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              data-testid="af-inbox-reconcile"
              onClick={() => void handleAction()}
            >
              <RefreshCw className="mr-1.5 size-3.5" />
              정리 다시 하기
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
