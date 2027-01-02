import type { ItemOf, RuntimeResponse, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, ClipboardCheck, ClipboardList, PencilLine, X } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { AskCardActions, AskCardHeader, AskCardSurface } from "@/components/nara/nara-ask";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars } from "@/lib/invisible-chars";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { matchesCombo } from "@/lib/shortcuts";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useWriteBlockedReason } from "@/lib/view-only";
import { Markdown } from "../markdown";

export function findPlanBeforeApproval(
  transcript: TranscriptState | undefined,
  itemId: string | null | undefined,
): string | undefined {
  if (!transcript || !itemId) return undefined;
  const entry = transcript.items[itemId];
  if (!entry) return undefined;
  const ids = transcript.threads[entry.threadId]?.itemIds ?? [];
  for (let i = ids.indexOf(itemId) - 1; i >= 0; i -= 1) {
    const before = transcript.items[ids[i] ?? ""];
    if (!before || before.turnId !== entry.turnId) return undefined;
    if (before.item.kind === "plan") return before.item.text;
  }
  return undefined;
}

type PlanAnswer =
  | { readonly kind: "approve" }
  | { readonly kind: "revise"; readonly message?: string }
  | { readonly kind: "stop" };

export function isEmptyPlanBody(text: string | null | undefined): boolean {
  if (typeof text !== "string") return true;
  const trimmed = text.trim();
  if (trimmed.length === 0) return true;
  const unfenced = trimmed
    .replace(/^```(?:json|markdown|md|text)?\s*/i, "")
    .replace(/\s*```$/i, "")
    .trim();
  if (unfenced.length === 0) return true;
  if (unfenced === "{}" || unfenced === "[]" || unfenced === "null") return true;
  if (unfenced.startsWith("{") && unfenced.endsWith("}")) {
    try {
      const parsed = JSON.parse(unfenced) as unknown;
      if (
        parsed !== null &&
        typeof parsed === "object" &&
        !Array.isArray(parsed) &&
        Object.keys(parsed as Record<string, unknown>).length === 0
      ) {
        return true;
      }
    } catch {
      return false;
    }
  }
  return false;
}

function resolveToolInputPlanBody(item: ItemOf<"approval_request">): string {
  const input = item.toolInput;
  if (typeof input === "string") return input;
  if (input !== null && typeof input === "object" && !Array.isArray(input)) {
    const rec = input as Record<string, unknown>;
    for (const key of ["plan", "content", "markdown", "text"] as const) {
      if (typeof rec[key] === "string") return rec[key];
    }
    if (Object.keys(rec).length === 0) return "{}";
  }
  return "";
}

export function PlanApprovalCard({
  item,
  sessionId,
  compact = false,
  plan,
  showPlanBody = false,
  disconnected,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact?: boolean;
  plan?: string;
  showPlanBody?: boolean;
  disconnected?: boolean;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const blockedReason = useWriteBlockedReason(disconnected);
  const inFlightRef = useRef(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const planFromTimeline = typeof plan === "string" && !isEmptyPlanBody(plan) ? plan : undefined;
  const resolvedPlan =
    planFromTimeline ??
    (() => {
      const fromToolInput = resolveToolInputPlanBody(item);
      if (!isEmptyPlanBody(fromToolInput)) return fromToolInput;
      return typeof plan === "string" ? plan : fromToolInput;
    })();
  const planEmpty = isEmptyPlanBody(resolvedPlan);
  const hasPrecedingPlanCard = !compact && !showPlanBody && planFromTimeline !== undefined;
  const showInlinePlanPreview = !planEmpty && !hasPrecedingPlanCard;

  const decide = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (answer: PlanAnswer) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      if (answer.kind === "approve" && planEmpty) {
        return Promise.reject(new Error("빈 계획은 승인할 수 없어요."));
      }
      const response: RuntimeResponse =
        answer.kind === "stop"
          ? { kind: "cancel" }
          : answer.kind === "approve"
            ? { kind: "approval", decision: "allow_once" }
            : {
                kind: "approval",
                decision: "deny",
                ...(answer.message ? { message: answer.message } : {}),
              };
      return client.respond(sessionId, item.requestId, response);
    },
    onSuccess: (_data, vars) => {
      const nextStatus = vars.kind === "approve" ? "resolved" : "dismissed";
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
    const stopped = item.status === "cancelled" || (!approved && item.decision === undefined);
    const Icon = approved ? ClipboardCheck : ClipboardList;
    return (
      <div
        data-part="ask"
        data-state="done"
        data-testid={`plan-approval-settled-${item.requestId}`}
        className="flex items-center gap-2 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2 text-[length:var(--t-body)] text-[var(--fg3)]"
      >
        <Icon
          className={cn("size-4 shrink-0", approved ? "text-status-done" : "text-muted-foreground")}
        />
        <span className="min-w-0 truncate">
          {approved ? "계획 승인됨" : stopped ? "계획 그만둠" : "고쳐 달라고 요청함"}
        </span>
        {item.decidedBy && item.decidedBy !== "user" && (
          <span className="ml-auto shrink-0 text-2xs">by {item.decidedBy}</span>
        )}
      </div>
    );
  }

  const busy = decide.isPending || decide.isSuccess;
  const actionDisabled = busy || Boolean(blockedReason);
  const approveDisabled = actionDisabled || planEmpty;
  const sendDecision = (answer: PlanAnswer) => {
    if (inFlightRef.current || busy || blockedReason || isClientDisconnected()) return;
    if (answer.kind === "approve" && planEmpty) return;
    inFlightRef.current = true;
    decide.mutate(answer);
  };
  const askRevision = () => sendDecision({ kind: "revise", message: feedback?.trim() });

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
            승인하기 전까지는 파일 쓰기·수정 권한이 열리지 않아요. 고쳐 달라고 하거나 그만둘 수
            있어요.
          </p>
        )}
        {planEmpty ? (
          <div
            role="alert"
            data-testid="plan-approval-empty-blocked"
            className="flex items-start gap-2 rounded-lg bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-2xs text-[var(--failed,var(--status-failed))]"
          >
            <AlertTriangle className="mt-0.5 size-3.5 shrink-0" />
            <span>
              계획 내용이 비어 있어 승인할 수 없어요. 계획을 채워 달라고 요청하거나 그만두기를
              선택하세요.
            </span>
          </div>
        ) : showInlinePlanPreview ? (
          <>
            <InvisibleCharsWarning
              count={countInvisibleControlChars([resolvedPlan])}
              testId="plan-approval-invisible-chars-warning"
            />
            <div
              data-testid="plan-approval-body"
              className="max-h-48 shrink-0 overflow-y-auto rounded-lg bg-[var(--sunk,var(--surface))] px-3 py-2 scroll-thin"
            >
              <Markdown visualizeInvisibleChars>{resolvedPlan}</Markdown>
            </div>
          </>
        ) : null}
        {feedback !== null && (
          <Textarea
            autoFocus
            value={feedback}
            onChange={(e) => setFeedback(e.target.value)}
            onKeyDown={(e) => {
              if (matchesCombo(e.nativeEvent, "mod+enter")) {
                e.preventDefault();
                if (e.repeat) return;
                if (!actionDisabled) askRevision();
              }
            }}
            placeholder="계획에서 바꿀 점을 적어 주세요 (선택)"
            aria-label="계획에 대한 의견"
            data-testid="plan-approval-revise-input"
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
                disabled={approveDisabled}
                data-testid="plan-approval-approve-btn"
                className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                onClick={() => sendDecision({ kind: "approve" })}
              >
                <Check /> 승인
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={actionDisabled}
                data-testid="plan-approval-revise-btn"
                onClick={() => setFeedback("")}
              >
                <PencilLine /> 고쳐 달라고 하기
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={actionDisabled}
                data-testid="plan-approval-stop-btn"
                className="text-muted-foreground hover:text-[var(--failed)]"
                onClick={() => sendDecision({ kind: "stop" })}
              >
                <X /> 그만두기
              </Button>
            </>
          ) : (
            <>
              <Button
                size="sm"
                disabled={actionDisabled}
                data-testid="plan-approval-revise-submit-btn"
                className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                onClick={askRevision}
              >
                <PencilLine /> 고쳐 달라고 하기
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
