import type { AfRun } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check,
  CheckCircle2,
  GitPullRequest,
  HelpCircle,
  Pause,
  Pin,
  Play,
  RefreshCw,
  RotateCcw,
  Trash2,
  XCircle,
} from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";

export function cardStateBadgeClass(state: string): string {
  switch (state.toUpperCase()) {
    case "RUNNING":
      return "border-blue-500/30 bg-blue-500/10 text-blue-500";
    case "STARTING":
    case "QUEUED":
      return "border-amber-500/30 bg-amber-500/10 text-amber-500";
    case "NEEDS_YOU":
      return "border-purple-500/30 bg-purple-500/10 text-purple-500 animate-pulse";
    case "READY_TO_MERGE":
    case "DONE":
      return "border-emerald-500/30 bg-emerald-500/10 text-emerald-500";
    case "BLOCKED":
    case "FAILED":
      return "border-rose-500/30 bg-rose-500/10 text-rose-500";
    case "ABORTING":
    case "CANCELLED":
      return "border-zinc-500/30 bg-zinc-500/10 text-zinc-400";
    default:
      return "border-border bg-muted text-muted-foreground";
  }
}

export function AfCardList({
  projectId,
  selectedRunId,
  onSelectRun,
}: {
  projectId: string;
  selectedRunId?: string | null;
  onSelectRun?: (runId: string | null) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [busyAction, setBusyAction] = useState<string | null>(null);

  const projectAf = afState?.projects?.find((p) => p.id === projectId);
  const cards = projectAf?.cards ?? afState?.cards?.filter((c) => c.project === projectId) ?? [];
  const runs = projectAf?.runs ?? afState?.runs?.filter((r) => r.project === projectId) ?? [];

  const runMap = new Map<string, AfRun>();
  for (const r of runs) {
    runMap.set(r.run, r);
  }

  const projectScope = projectAf?.scope;

  const executeAf = async (
    actionKey: string,
    op: string,
    body: Record<string, unknown>,
    successMsg?: string,
  ) => {
    setBusyAction(actionKey);
    try {
      await client.afOp(op, body);
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (successMsg) {
        toast.success(successMsg);
      }
    } catch (err) {
      toast.error("조작 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusyAction(null);
    }
  };

  if (cards.length === 0 && runs.length === 0) {
    return (
      <div
        data-testid="af-cards-empty"
        className="rounded-xl border border-dashed border-border px-4 py-8 text-center text-xs text-muted-foreground"
      >
        등록된 AgentFlow 작업(카드)이 없습니다.
      </div>
    );
  }

  return (
    <div className="space-y-3" data-testid="af-card-list">
      {cards.map((card) => {
        const matchingRun = card.run ? runMap.get(card.run) : undefined;
        const cardKey = card.key;
        const isSelected = Boolean(card.run && card.run === selectedRunId);
        const grade = matchingRun?.scope?.grade ?? projectScope?.grade;
        const containment = matchingRun?.scope?.containment ?? projectScope?.containment;
        const cleanupPending = matchingRun?.cleanup?.pending ?? [];
        const actions = matchingRun?.actions ?? [];

        return (
          <div
            key={cardKey}
            data-testid={`af-card-${cardKey}`}
            data-state={card.card_state}
            className={cn(
              "rounded-xl border border-border bg-card p-4 transition-colors",
              isSelected && "border-primary ring-1 ring-primary/40",
            )}
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="font-mono text-xs font-semibold text-foreground">
                  {card.title || cardKey}
                </span>
                <span
                  data-testid="af-card-state"
                  className={cn(
                    "inline-flex items-center rounded border px-1.5 py-0.5 text-2xs font-medium uppercase",
                    cardStateBadgeClass(card.card_state),
                  )}
                >
                  {card.card_state}
                </span>
                {grade && (
                  <span
                    data-testid="af-scope-grade"
                    className="inline-flex items-center rounded bg-secondary px-1.5 py-0.5 text-3xs font-medium text-secondary-foreground"
                  >
                    Grade: {grade}
                  </span>
                )}
                {containment && (
                  <span
                    data-testid="af-scope-containment"
                    className="inline-flex items-center rounded bg-secondary px-1.5 py-0.5 text-3xs font-medium text-secondary-foreground"
                  >
                    {containment}
                  </span>
                )}
                {cleanupPending.length > 0 && (
                  <span
                    data-testid="af-cleanup-pending"
                    className="inline-flex items-center rounded border border-amber-500/30 px-1.5 py-0.5 text-3xs font-medium text-amber-500"
                  >
                    정리 대기: {cleanupPending.length}
                  </span>
                )}
              </div>

              {card.run && (
                <button
                  type="button"
                  data-testid={`af-card-select-run-${card.run}`}
                  onClick={() =>
                    onSelectRun?.(card.run === selectedRunId ? null : (card.run ?? null))
                  }
                  className="font-mono text-2xs text-muted-foreground hover:text-foreground cursor-pointer underline decoration-dotted"
                >
                  run: {card.run}
                </button>
              )}
            </div>

            <div className="mt-2 flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
              {card.origin && <span>출처: {card.origin}</span>}
              {card.provider && <span>모델: {card.provider}</span>}
              {card.host && <span>호스트: {card.host}</span>}
              {matchingRun?.worktree && (
                <span className="truncate font-mono">경로: {matchingRun.worktree}</span>
              )}
            </div>

            <div className="mt-3 flex flex-wrap items-center gap-1.5 pt-2 border-t border-border/40">
              {card.card_state === "QUEUED" && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-start"
                  onClick={() =>
                    void executeAf(
                      `start-${cardKey}`,
                      "start",
                      {
                        project: projectId,
                        card: card.origin?.startsWith("card:")
                          ? card.origin.slice("card:".length)
                          : cardKey,
                        title: card.title || cardKey,
                      },
                      "작업을 시작했습니다.",
                    )
                  }
                >
                  <Play className="mr-1 size-3" />
                  시작
                </Button>
              )}

              {(card.card_state === "DONE" ||
                card.card_state === "CANCELLED" ||
                card.card_state === "FAILED") && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-restart"
                  onClick={() =>
                    void executeAf(
                      `restart-${cardKey}`,
                      "start",
                      {
                        project: projectId,
                        card: card.origin?.startsWith("card:")
                          ? card.origin.slice("card:".length)
                          : cardKey,
                        title: card.title || cardKey,
                      },
                      "작업을 다시 시작했습니다.",
                    )
                  }
                >
                  <RotateCcw className="mr-1 size-3" />
                  다시 시작
                </Button>
              )}

              {card.run && card.card_state === "RUNNING" && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-pause"
                  onClick={() =>
                    void executeAf(
                      `pause-${card.run}`,
                      "pause",
                      { project: projectId, run: card.run },
                      "작업을 일시정지했습니다.",
                    )
                  }
                >
                  <Pause className="mr-1 size-3" />
                  일시정지
                </Button>
              )}

              {card.run && (card.card_state === "BLOCKED" || matchingRun?.desired === "paused") && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-resume"
                  onClick={() =>
                    void executeAf(
                      `resume-${card.run}`,
                      "resume",
                      { project: projectId, run: card.run },
                      "작업을 재개했습니다.",
                    )
                  }
                >
                  <Play className="mr-1 size-3" />
                  재개
                </Button>
              )}

              {card.card_state !== "DONE" &&
                card.card_state !== "CANCELLED" &&
                card.card_state !== "ABORTING" && (
                  <Button
                    size="sm"
                    variant="destructive"
                    disabled={Boolean(busyAction)}
                    data-testid="af-action-abort"
                    onClick={() => {
                      const originCard = card.origin?.startsWith("card:")
                        ? card.origin.slice("card:".length)
                        : undefined;
                      if (originCard) {
                        void executeAf(
                          `abort-${cardKey}`,
                          "abort",
                          { project: projectId, card: originCard },
                          "작업 취소를 요청했습니다.",
                        );
                      } else if (card.run) {
                        void executeAf(
                          `abort-run-${card.run}`,
                          "abort-run",
                          { project: projectId, run: card.run },
                          "작업 취소를 요청했습니다.",
                        );
                      }
                    }}
                  >
                    <XCircle className="mr-1 size-3" />
                    취소
                  </Button>
                )}

              {card.run && card.card_state === "READY_TO_MERGE" && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-publish"
                  onClick={() =>
                    void executeAf(
                      `publish-${card.run}`,
                      "publish",
                      { project: projectId, run: card.run },
                      "PR 작성을 요청했습니다.",
                    )
                  }
                >
                  <GitPullRequest className="mr-1 size-3" />
                  PR 만들기
                </Button>
              )}

              {card.run && (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-reconcile"
                  onClick={() =>
                    void executeAf(
                      `reconcile-${card.run}`,
                      "reconcile",
                      { project: projectId, run: card.run },
                      "정리 다시 하기를 요청했습니다.",
                    )
                  }
                >
                  <RefreshCw className="mr-1 size-3" />
                  정리 다시 하기
                </Button>
              )}

              <Button
                size="sm"
                variant="ghost"
                disabled={Boolean(busyAction)}
                data-testid="af-action-claim"
                onClick={() =>
                  void executeAf(
                    `claim-${cardKey}`,
                    "claim",
                    {
                      project: projectId,
                      card: card.origin?.startsWith("card:")
                        ? card.origin.slice("card:".length)
                        : cardKey,
                    },
                    "작업을 이 호스트에 연결했습니다.",
                  )
                }
              >
                <Pin className="mr-1 size-3" />
                여기에 붙이기
              </Button>

              {card.run && matchingRun?.worktree && (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-gc"
                  onClick={() =>
                    void executeAf(
                      `gc-${card.run}`,
                      "gc",
                      { project: projectId, run: card.run },
                      "워크트리 정리를 요청했습니다.",
                    )
                  }
                >
                  <Trash2 className="mr-1 size-3" />
                  워크트리 정리
                </Button>
              )}

              {card.run &&
                actions.map((act, index) => {
                  const actOp = act.op as string;
                  const actLabel = (act.label as string) || actOp;
                  if (actOp === "approve") {
                    return (
                      <Button
                        key={`${card.run}-act-${actOp}-${actLabel}`}
                        size="sm"
                        variant="default"
                        disabled={Boolean(busyAction)}
                        data-testid={`af-action-approve-${index}`}
                        onClick={() =>
                          void executeAf(
                            `act-${card.run}-${index}`,
                            "act",
                            { project: projectId, run: card.run, op: "approve", index },
                            "승인되었습니다.",
                          )
                        }
                      >
                        <Check className="mr-1 size-3" />
                        {actLabel || "승인"}
                      </Button>
                    );
                  }
                  if (actOp === "spec_approve" || actOp === "spec_confirm") {
                    return (
                      <Button
                        key={`${card.run}-act-${actOp}-${actLabel}`}
                        size="sm"
                        variant="default"
                        disabled={Boolean(busyAction)}
                        data-testid={`af-action-spec-${index}`}
                        onClick={() =>
                          void executeAf(
                            `act-${card.run}-${index}`,
                            "act",
                            { project: projectId, run: card.run, op: actOp, index },
                            "규격이 승인되었습니다.",
                          )
                        }
                      >
                        <CheckCircle2 className="mr-1 size-3" />
                        {actLabel || "규격 승인"}
                      </Button>
                    );
                  }
                  if (actOp === "decide") {
                    const choices = Array.isArray(act.choices)
                      ? (act.choices as Array<{ label: string }>)
                      : [];
                    return (
                      <div
                        key={`${card.run}-act-${actOp}-${actLabel}`}
                        className="flex items-center gap-1"
                      >
                        {choices.map((c, cIdx) => (
                          <Button
                            key={`${card.run}-choice-${c.label}`}
                            size="sm"
                            variant="outline"
                            disabled={Boolean(busyAction)}
                            data-testid={`af-action-decide-${index}-${cIdx}`}
                            onClick={() =>
                              void executeAf(
                                `act-${card.run}-${index}-${cIdx}`,
                                "act",
                                {
                                  project: projectId,
                                  run: card.run,
                                  op: "decide",
                                  index,
                                  choice: c.label,
                                },
                                `${c.label} 결정이 전달되었습니다.`,
                              )
                            }
                          >
                            <HelpCircle className="mr-1 size-3" />
                            {c.label}
                          </Button>
                        ))}
                      </div>
                    );
                  }
                  return null;
                })}
            </div>
          </div>
        );
      })}
    </div>
  );
}
