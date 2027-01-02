import type { ItemOf } from "@codeden/contracts";
import {
  ArrowUpRight,
  Bot,
  CheckCircle2,
  CircleSlash,
  Loader2,
  Square,
  XCircle,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { subagentCostLines, subagentCostText } from "@/components/usage/format";
import { useSubagentCost } from "@/components/usage/subagent-cost";
import { subagentState, subagentStatsParts, subagentStatsTitle } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { threadItems } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { entryLabel } from "../work/tool-meta";
import { useSubagentStop } from "./use-subagent-stop";

/** Latest activity line of the child thread, for the live status. */
function useChildActivity(
  sessionId: string,
  threadId: string,
): { line: string | null; steps: number } {
  return useTranscriptsStore(
    useShallow((s) => {
      const t = s.byId[sessionId];
      if (!t) return { line: null, steps: 0 };
      const items = threadItems(t, threadId);
      const last = items.at(-1)?.item;
      let line: string | null = null;
      if (last?.kind === "assistant_message") line = last.text.split(/(?<=[.!?])\s/)[0] ?? null;
      else if (last?.kind === "tool_call" || last?.kind === "reasoning") {
        const l = entryLabel(last);
        line = [l.verb, l.target].filter(Boolean).join(" ");
      }
      return { line, steps: items.length };
    }),
  );
}

/**
 * Compact subagent card with live status and, once finished, what it cost and the tokens,
 * tool calls and duration its provider reported; opens the child thread in the right panel
 * (§7.3).
 */
export function SubagentCard({ item, sessionId }: { item: ItemOf<"subagent">; sessionId: string }) {
  const openChild = useLayoutStore((s) => s.openChildThread);
  const { line, steps } = useChildActivity(sessionId, item.childThreadId);
  const { cost, billing } = useSubagentCost(sessionId, item);
  const { canStop, stopPhase, requestStop } = useSubagentStop(sessionId, item);
  const { lang, t } = useI18n();
  const connectionLost = useLiveConnectionLost();
  const state = subagentState(item);
  const running = state === "in_progress";
  const failed = state === "failed";
  const finished = state === "completed";
  const statusText = t(`status.subagent.${state}`);
  const costText = running ? null : subagentCostText(cost);
  const stats = running
    ? []
    : [...(costText ? [costText] : []), ...subagentStatsParts(item.stats, lang)];
  const title = [...subagentCostLines(cost, billing), subagentStatsTitle(item.stats, lang)]
    .filter(Boolean)
    .join("\n");
  const stopTargetLabel = item.description ?? item.agentType ?? "하위 작업";

  return (
    <div
      data-testid="subagent-card"
      data-part="run"
      data-subagent-item-id={item.id}
      data-child-thread-id={item.childThreadId}
      data-status={item.status}
      className="group flex w-full items-center gap-2 rounded-[var(--r-lg)] bg-[var(--card)] px-3.5 py-3 shadow-[var(--lift-1)] transition-colors hover:bg-[var(--hov)]"
    >
      <button
        type="button"
        onClick={() => openChild(sessionId, item.childThreadId)}
        className="nara-focus-inset flex min-w-0 flex-1 items-start gap-3 rounded-[var(--r-md)] text-left"
      >
        <span className="relative mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-lg bg-chart-4/12 text-chart-4">
          <Bot className="size-4" />
          {running && (
            <span className="absolute -top-0.5 -right-0.5 size-2.5 rounded-full border-2 border-card bg-status-running" />
          )}
        </span>
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-2">
            <span className="min-w-0 truncate text-[length:var(--t-ui)] font-medium">
              {item.description ?? t("usage.cost.subagentFallback")}
            </span>
            {item.agentType && (
              <span className="shrink-0 rounded-full bg-muted px-2 py-[var(--s0_5u)] font-mono text-3xs text-muted-foreground">
                {item.agentType}
              </span>
            )}
          </span>
          <span
            className={cn(
              "mt-1 flex items-center gap-1.5 text-2xs",
              running ? "text-muted-foreground" : "text-muted-foreground/80",
            )}
          >
            {running ? (
              <Loader2
                className={cn(
                  "size-3 shrink-0 text-status-running",
                  !connectionLost && "animate-spin",
                )}
              />
            ) : failed ? (
              <XCircle className="size-3 shrink-0 text-status-failed" />
            ) : finished ? (
              <CheckCircle2 className="size-3 shrink-0 text-status-done" />
            ) : (
              <CircleSlash className="size-3 shrink-0 text-muted-foreground" />
            )}
            <span className={cn("truncate", running && !connectionLost && "text-shine")}>
              {running ? (line ?? statusText) : (item.summary ?? statusText)}
            </span>
            {stats.length > 0 ? (
              <span
                data-testid="subagent-figures"
                className="shrink-0 text-muted-foreground/60 tabular-nums"
                title={title}
              >
                · {stats.join(" · ")}
              </span>
            ) : (
              steps > 0 && (
                <span className="shrink-0 text-muted-foreground/60 tabular-nums">
                  {t("usage.cost.subagentSteps", { count: steps })}
                </span>
              )
            )}
          </span>
        </span>
        <span className="flex shrink-0 items-center gap-1 self-center text-2xs text-muted-foreground opacity-70 transition-opacity group-hover:opacity-100">
          {t("stopAll.open")} <ArrowUpRight className="size-3.5" />
        </span>
      </button>
      {canStop ? (
        <button
          type="button"
          data-testid="subagent-stop-button"
          aria-label={`${stopTargetLabel} 멈추기`}
          onClick={() => void requestStop()}
          className="nara-focus-inset inline-flex shrink-0 items-center gap-1 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 py-1 text-2xs font-medium text-[var(--failed)] transition-colors hover:bg-[var(--s3)]"
        >
          <Square className="size-2.5 fill-current" />
          <span>멈추기</span>
        </button>
      ) : stopPhase === "stopping" ? (
        <span
          data-testid="subagent-stop-status"
          data-stop-phase="stopping"
          className="inline-flex shrink-0 items-center gap-1 rounded-md border border-border bg-muted px-2.5 py-1 text-2xs font-medium text-muted-foreground"
        >
          <Loader2 className={cn("size-2.5", !connectionLost && "animate-spin")} />
          <span>멈추는 중…</span>
        </span>
      ) : stopPhase === "requested" ? (
        <span
          data-testid="subagent-stop-status"
          data-stop-phase="requested"
          className="inline-flex shrink-0 items-center rounded-md border border-border bg-muted px-2.5 py-1 text-2xs font-medium text-muted-foreground"
        >
          멈춤 요청됨
        </span>
      ) : stopPhase === "unknown" ? (
        <span
          data-testid="subagent-stop-status"
          data-stop-phase="unknown"
          className="inline-flex shrink-0 items-center rounded-md border border-status-waiting/30 bg-status-waiting/10 px-2.5 py-1 text-2xs font-medium text-status-waiting"
        >
          결과 확인 필요
        </span>
      ) : null}
    </div>
  );
}
