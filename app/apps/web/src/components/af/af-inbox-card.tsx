import { AfActionChoice, afActionChoiceKey, type InboxItem } from "@codeden/contracts";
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
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { afPendingMessage } from "./af-feedback";
import { BEST_EFFORT_NOTICE, isBestEffortGrade, isBestEffortStdout } from "./af-scope-badge";
import { AfTextDecision } from "./af-text-decision";

export function AfInboxCard({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [busy, setBusy] = useState(false);
  const [bestEffortNotice, setBestEffortNotice] = useState(false);

  const afPayload = (item.resolution as unknown as { af?: Record<string, unknown> })?.af;
  const op = typeof afPayload?.op === "string" ? afPayload.op : null;
  const body = (afPayload?.body as Record<string, unknown>) ?? null;
  const action = (afPayload?.action as Record<string, unknown>) ?? null;
  const choices = Array.isArray(action?.choices) ? action.choices : [];
  const projectGrade =
    (item.projectId
      ? afState?.projects.find((p) => p.id === item.projectId)?.scope?.grade
      : undefined) ?? afState?.scope?.grade;

  const handleAction = async (overrideBody?: Record<string, unknown>) => {
    if (!op || !body) return false;
    setBusy(true);
    try {
      const result = await client.afOp(op, overrideBody ?? body);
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

  const kindLabel = () => {
    const kind = item.kind as string;
    switch (kind) {
      case "approval":
        return "승인 요청";
      case "question":
        return "질문 / 결정";
      case "spec_approval":
        return "규격 승인";
      case "run_failed":
        return "실행 실패";
      case "pr_review":
        return "PR 준비됨";
      case "cleanup_failed":
        return "정리 실패";
      case "attach_failed":
        return "세션 연결 실패";
      case "conflict":
        return "파일 충돌";
      default:
        return item.kind;
    }
  };

  return (
    <div
      data-testid={`af-inbox-entry-${item.id}`}
      className="rounded-xl border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_28%,var(--line,var(--border)))] bg-[var(--s1,var(--card))] p-4 space-y-3 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
    >
      <div className="flex items-center gap-2">
        <span className="inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_12%,transparent)] px-2 py-0.5 font-mono text-3xs font-medium uppercase text-[var(--needs,var(--status-waiting))]">
          {kindLabel()}
        </span>
        <h3 className="text-sm font-semibold text-[var(--fg,var(--foreground))]">{item.title}</h3>
      </div>

      {item.body && (
        <p className="text-xs text-[var(--fg3,var(--muted-foreground))] whitespace-pre-wrap leading-relaxed">
          {item.body}
        </p>
      )}

      {item.kind === "conflict" &&
        Array.isArray(afPayload?.files) &&
        afPayload.files.length > 0 && (
          <div
            data-testid="af-inbox-conflict-files"
            className="flex flex-wrap gap-1.5 font-mono text-3xs text-[var(--needs,var(--status-waiting))]"
          >
            {afPayload.files
              .filter((f): f is string => typeof f === "string")
              .map((file) => (
                <span
                  key={file}
                  className="rounded-full border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_12%,transparent)] px-2 py-0.5"
                >
                  {file}
                </span>
              ))}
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

      {op && body && (
        <div className="flex flex-wrap items-center gap-2 border-t border-[var(--line,var(--border))] pt-2.5">
          {op === "act" && action?.op === "approve" && (
            <Button
              size="sm"
              disabled={busy}
              data-testid="af-inbox-approve"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => void handleAction()}
            >
              <Check className="mr-1.5 size-3.5" />
              {(action.label as string) || "승인"}
            </Button>
          )}

          {op === "act" && (action?.op === "spec_approve" || action?.op === "spec_confirm") && (
            <Button
              size="sm"
              disabled={busy}
              data-testid="af-inbox-spec-approve"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => void handleAction()}
            >
              <CheckCircle2 className="mr-1.5 size-3.5" />
              {(action.label as string) || "규격 승인"}
            </Button>
          )}

          {op === "act" && action?.op === "decide" && action.input === "text" && (
            <AfTextDecision
              key={String(body.action_key)}
              question={
                typeof action.question === "string" && !item.body ? action.question : "답변"
              }
              busy={busy}
              onAnswer={(text) => handleAction({ ...body, text })}
            />
          )}

          {op === "act" &&
            action?.op === "decide" &&
            action.input !== "text" &&
            choices.length > 0 && (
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
                      {label}
                    </Button>
                  );
                })}
              </div>
            )}

          {(op === "abort" || op === "abort-run") && (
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

          {op === "publish" && (
            <Button
              size="sm"
              disabled={busy}
              data-testid="af-inbox-publish"
              onClick={() => void handleAction()}
            >
              <GitPullRequest className="mr-1.5 size-3.5" />
              PR 만들기
            </Button>
          )}

          {op === "reconcile" && (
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
