import type { ItemOf, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, ClipboardCheck, ClipboardList, PencilLine } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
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
      <div className="flex items-center gap-2 rounded-lg border border-border bg-card/50 px-3 py-2 text-[13px] text-muted-foreground">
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
    <div
      className="overflow-hidden rounded-xl border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[var(--s1,var(--card))] shadow-[var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))] animate-rise"
      data-testid="plan-approval"
    >
      <div className="flex items-center gap-2 border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_22%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-3.5 py-2">
        <ClipboardCheck className="size-4 text-[var(--needs,var(--status-waiting))]" />
        <span className="text-2xs font-semibold tracking-wider text-[var(--needs,var(--status-waiting))] uppercase">
          Plan ready
        </span>
      </div>
      <div className="space-y-2.5 px-3.5 py-3 wrap-break-word">
        <p className="text-[14px] font-medium text-[var(--fg,var(--foreground))]">
          Start implementing this plan?
        </p>
        {!compact && (
          <p className="text-[13px] leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            Approve to let the agent make the changes with this session's permissions, or keep it
            planning and say what to change.
          </p>
        )}
        {compact && plan && (
          <div className="max-h-48 overflow-y-auto rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-3 py-2 scroll-thin">
            <Markdown>{plan}</Markdown>
          </div>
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
            placeholder="What should change in the plan? (optional)"
            aria-label="Feedback on the plan"
            className="min-h-20 text-[13px]"
          />
        )}
        {blockedReason ? (
          <div
            role="alert"
            className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-2xs text-[var(--failed,var(--status-failed))]"
          >
            {blockedReason}
          </div>
        ) : null}
        <div className="flex flex-wrap items-center gap-2 pt-0.5">
          {feedback === null ? (
            <>
              <Button
                size="sm"
                disabled={actionDisabled}
                className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                onClick={() => sendDecision({ decision: "allow_once" })}
              >
                <Check /> Approve plan
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={actionDisabled}
                onClick={() => setFeedback("")}
              >
                <PencilLine /> Keep planning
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
                <PencilLine /> Keep planning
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
        </div>
      </div>
    </div>
  );
}
