import type { ItemOf, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, ClipboardCheck, ClipboardList, PencilLine } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { AskCardActions, AskCardHeader, AskCardSurface } from "@/components/nara/nara-ask";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { matchesCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useWriteBlockedReason } from "@/lib/view-only";
import { Markdown } from "../markdown";

type Answer = { decision: "allow_once" | "deny"; message?: string };

/**
 * The approval that ends plan mode (`action: "plan"`). Approving lets the agent implement the
 * plan at the session's permission level; "Keep planning" sends optional feedback and the
 * agent revises the plan. `plan` is the plan text, shown where the plan card isn't (inbox).
 */
export function PlanApprovalCard({
  item,
  sessionId,
  compact = false,
  plan,
  disconnected,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact?: boolean;
  plan?: string;
  disconnected?: boolean;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const blockedReason = useWriteBlockedReason(disconnected);
  const inFlightRef = useRef(false);
  /** Feedback being written for "Keep planning"; null while the box is closed. */
  const [feedback, setFeedback] = useState<string | null>(null);
  const decide = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({ decision, message }: Answer) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.respond(sessionId, item.requestId, {
        kind: "approval",
        decision,
        ...(message ? { message } : {}),
      });
    },
    onSuccess: (_data, vars) => {
      const nextStatus = vars.decision === "deny" ? "dismissed" : "resolved";
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s
          ? {
              ...s,
              inbox: s.inbox.map((entry) =>
                entry.sessionId === sessionId &&
                entry.requestId === item.requestId &&
                entry.status === "open"
                  ? { ...entry, status: nextStatus }
                  : entry,
              ),
            }
          : s,
      );
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
    },
    onError: (e) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
      toast.error("Couldn't send the decision", { description: e.message });
    },
    onSettled: () => {
      inFlightRef.current = false;
    },
  });

  if (item.status !== "in_progress") {
    const approved = item.decision !== undefined && item.decision !== "deny";
    const Icon = approved ? ClipboardCheck : ClipboardList;
    return (
      <div
        data-part="ask"
        data-state="done"
        className="flex items-center gap-2 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2 text-[length:var(--t-body)] text-[var(--fg3)]"
      >
        <Icon
          className={cn("size-4 shrink-0", approved ? "text-status-done" : "text-muted-foreground")}
        />
        <span className="min-w-0 truncate">
          {approved ? "Plan approved" : item.decision ? "Kept planning" : "Plan review cancelled"}
        </span>
        {item.decidedBy && item.decidedBy !== "user" && (
          <span className="ml-auto shrink-0 text-2xs">by {item.decidedBy}</span>
        )}
      </div>
    );
  }

  const busy = decide.isPending || decide.isSuccess;
  const actionDisabled = busy || Boolean(blockedReason);
  const sendDecision = (answer: Answer) => {
    if (inFlightRef.current || busy || blockedReason || isClientDisconnected()) return;
    inFlightRef.current = true;
    decide.mutate(answer);
  };
  const keepPlanning = () => sendDecision({ decision: "deny", message: feedback?.trim() });
  return (
    <AskCardSurface state="waiting" className="animate-rise" data-testid="plan-approval">
      <AskCardHeader>
        <ClipboardCheck className="size-4 text-[var(--needs)]" />
        <span className="text-2xs font-semibold tracking-wider text-[var(--needs)] uppercase">
          계획 준비됨
        </span>
      </AskCardHeader>
      <div className="flex min-w-0 flex-col gap-[var(--s3u)] px-3.5 py-3.5 wrap-break-word">
        <p className="text-[length:var(--t-body)] font-medium text-[var(--fg,var(--foreground))]">
          이 계획대로 진행할까요?
        </p>
        {!compact && (
          <p className="text-[length:var(--t-ui)] leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            승인하면 이 대화의 권한으로 변경을 진행해요. 더 다듬으려면 바꿀 점을 적어 주세요.
          </p>
        )}
        {compact && plan && (
          <>
            <InvisibleCharsWarning
              count={countInvisibleControlChars([plan])}
              testId="plan-approval-invisible-chars-warning"
            />
            <div className="max-h-48 shrink-0 overflow-y-auto rounded-lg bg-[var(--sunk,var(--surface))] px-3 py-2 scroll-thin">
              <Markdown>{formatVisibleApprovalText(plan)}</Markdown>
            </div>
          </>
        )}
        {feedback !== null && (
          <Textarea
            autoFocus
            value={feedback}
            onChange={(e) => setFeedback(e.target.value)}
            onKeyDown={(e) => {
              if (matchesCombo(e.nativeEvent, "mod+enter")) {
                e.preventDefault();
                if (e.repeat) return;
                if (!actionDisabled) keepPlanning();
              }
            }}
            placeholder="계획에서 바꿀 점을 적어 주세요 (선택)"
            aria-label="계획에 대한 의견"
            className="min-h-20 text-[length:var(--t-ui)]"
          />
        )}
        {blockedReason ? (
          <div
            role="alert"
            className="rounded-lg bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-2xs text-[var(--failed,var(--status-failed))]"
          >
            {blockedReason}
          </div>
        ) : null}
        <AskCardActions className="mt-[var(--s1u)]">
          {feedback === null ? (
            <>
              <Button
                size="sm"
                disabled={actionDisabled}
                className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                onClick={() => sendDecision({ decision: "allow_once" })}
              >
                <Check /> 계획 승인
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={actionDisabled}
                onClick={() => setFeedback("")}
              >
                <PencilLine /> 계속 계획하기
              </Button>
            </>
          ) : (
            <>
              <Button
                size="sm"
                disabled={actionDisabled}
                className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                onClick={keepPlanning}
              >
                <PencilLine /> 계속 계획하기
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                className="text-muted-foreground"
                onClick={() => setFeedback(null)}
              >
                {t("ambient.cancel")}
              </Button>
            </>
          )}
        </AskCardActions>
      </div>
    </AskCardSurface>
  );
}
