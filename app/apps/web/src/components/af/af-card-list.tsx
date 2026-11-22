import type { AfCard, AfRun } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check,
  CheckCircle2,
  GitPullRequest,
  HelpCircle,
  Pause,
  Pin,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Trash2,
  XCircle,
} from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";

export function cardStateBadgeClass(state: string): string {
  switch (state.toUpperCase()) {
    case "WORKING":
      return "border-blue-500/30 bg-blue-500/10 text-blue-500";
    case "IDLE":
      return "border-sky-500/30 bg-sky-500/10 text-sky-500";
    case "QUEUED":
      return "border-amber-500/30 bg-amber-500/10 text-amber-500";
    case "PAUSED":
      return "border-yellow-500/30 bg-yellow-500/10 text-yellow-500";
    case "NEEDS_YOU":
      return "border-purple-500/30 bg-purple-500/10 text-purple-500 animate-pulse";
    case "READY_TO_MERGE":
    case "PR_OPEN":
    case "MERGED":
      return "border-emerald-500/30 bg-emerald-500/10 text-emerald-500";
    case "BLOCKED":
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

  const [startDialogOpen, setStartDialogOpen] = useState(false);
  const [startTargetCard, setStartTargetCard] = useState<AfCard | null>(null);
  const [startTitle, setStartTitle] = useState("");
  const [startTask, setStartTask] = useState("");
  const [startProvider, setStartProvider] = useState<"claude" | "codex">("claude");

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
      const res = (await client.afOp(op, body)) as { code?: number };
      await queryClient.refetchQueries({ queryKey: snapshotKey });
      if (res?.code === 4) {
        toast.info("취소가 접수되었습니다 (정리 대기 중)");
      } else if (successMsg) {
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

  const openStartDialog = (card: AfCard | null) => {
    setStartTargetCard(card);
    setStartTitle(card?.title || card?.key || "");
    setStartTask(card?.title || card?.key || "");
    setStartProvider(card?.provider === "codex" ? "codex" : "claude");
    setStartDialogOpen(true);
  };

  const onStartSubmit = async () => {
    if (!startTitle.trim()) {
      toast.error("제목을 입력해주세요.");
      return;
    }
    if (!startTask.trim()) {
      toast.error("작업 내용을 입력해주세요.");
      return;
    }
    const cardKey = startTargetCard?.origin?.startsWith("card:")
      ? startTargetCard.origin.slice("card:".length)
      : undefined;

    await executeAf(
      `start-${cardKey ?? "new"}`,
      "start",
      {
        project: projectId,
        card: cardKey,
        title: startTitle.trim(),
        task: startTask.trim(),
        provider: startProvider,
        composition: "single",
      },
      "작업을 시작했습니다.",
    );
    setStartDialogOpen(false);
  };

  const renderStartDialog = () => (
    <Dialog open={startDialogOpen} onOpenChange={setStartDialogOpen}>
      <DialogContent data-testid="af-start-dialog">
        <DialogHeader>
          <DialogTitle>{startTargetCard ? "작업 시작" : "새 AgentFlow 작업 시작"}</DialogTitle>
          <DialogDescription>실행할 작업 내용과 모델 제공자를 지정하세요.</DialogDescription>
        </DialogHeader>
        <div className="space-y-3 py-2 text-sm">
          <div className="space-y-1">
            <label htmlFor="af-task-title" className="text-xs font-medium text-foreground">
              작업 제목
            </label>
            <Input
              id="af-task-title"
              data-testid="af-task-title-input"
              value={startTitle}
              onChange={(e) => setStartTitle(e.target.value)}
              placeholder="예: 카드 목록 화면 구현"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="af-task-desc" className="text-xs font-medium text-foreground">
              작업 내용 (Task)
            </label>
            <Input
              id="af-task-desc"
              data-testid="af-task-desc-input"
              value={startTask}
              onChange={(e) => setStartTask(e.target.value)}
              placeholder="실행할 작업을 상세히 입력하세요"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="af-task-provider" className="text-xs font-medium text-foreground">
              모델 제공자
            </label>
            <select
              id="af-task-provider"
              data-testid="af-task-provider-select"
              value={startProvider}
              onChange={(e) => setStartProvider(e.target.value as "claude" | "codex")}
              className="w-full rounded-md border border-border bg-background px-3 py-1.5 text-xs text-foreground"
            >
              <option value="claude">Claude</option>
              <option value="codex">Codex</option>
            </select>
          </div>
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => setStartDialogOpen(false)}>
            취소
          </Button>
          <Button
            data-testid="af-start-dialog-submit"
            onClick={onStartSubmit}
            disabled={Boolean(busyAction)}
          >
            시작하기
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );

  if (cards.length === 0 && runs.length === 0) {
    return (
      <div
        data-testid="af-cards-empty"
        className="rounded-xl border border-dashed border-border px-4 py-8 text-center text-xs text-muted-foreground space-y-3"
      >
        <p>등록된 AgentFlow 작업(카드)이 없습니다.</p>
        <Button
          size="sm"
          variant="outline"
          data-testid="af-action-new-task"
          onClick={() => openStartDialog(null)}
        >
          <Plus className="mr-1 size-3" />새 작업 시작
        </Button>
        {renderStartDialog()}
      </div>
    );
  }

  return (
    <div className="space-y-3" data-testid="af-card-list">
      <div className="flex items-center justify-between pb-1">
        <span className="text-xs font-medium text-muted-foreground">작업 카드 목록</span>
        <Button
          size="sm"
          variant="outline"
          data-testid="af-action-new-task"
          onClick={() => openStartDialog(null)}
        >
          <Plus className="mr-1 size-3" />새 작업 시작
        </Button>
      </div>

      {cards.map((card) => {
        const matchingRun = card.run ? runMap.get(card.run) : undefined;
        const cardKey = card.key;
        const isSelected = Boolean(card.run && card.run === selectedRunId);
        const grade = matchingRun?.scope?.grade ?? projectScope?.grade;
        const containment = matchingRun?.scope?.containment ?? projectScope?.containment;
        const cleanupPending = matchingRun?.cleanup?.pending?.length
          ? matchingRun.cleanup.pending
          : ((card as { cleanup?: { pending?: unknown[] } }).cleanup?.pending ?? []);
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
                    정리 대기:{" "}
                    {cleanupPending
                      .map((p) => (typeof p === "string" ? p : JSON.stringify(p)))
                      .join(", ")}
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
              {!card.run && card.card_state === "IDLE" && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-start"
                  onClick={() => openStartDialog(card)}
                >
                  <Play className="mr-1 size-3" />
                  시작
                </Button>
              )}

              {(card.card_state === "CANCELLED" || card.card_state === "MERGED") && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-restart"
                  onClick={() => openStartDialog(card)}
                >
                  <RotateCcw className="mr-1 size-3" />
                  다시 시작
                </Button>
              )}

              {card.run &&
                (card.card_state === "WORKING" ||
                  card.card_state === "IDLE" ||
                  card.card_state === "NEEDS_YOU") && (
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

              {card.run && card.card_state === "PAUSED" && matchingRun?.desired !== "held" && (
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

              {card.card_state !== "CANCELLED" &&
                card.card_state !== "MERGED" &&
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

              {(card.run || (card.cleanup?.pending && card.cleanup.pending.length > 0)) && (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={Boolean(busyAction)}
                  data-testid="af-action-reconcile"
                  onClick={() => {
                    if (card.run) {
                      void executeAf(
                        `reconcile-${card.run}`,
                        "reconcile",
                        { project: projectId, run: card.run },
                        "정리 다시 하기를 요청했습니다.",
                      );
                    } else {
                      const cardId = card.origin?.startsWith("card:")
                        ? card.origin.slice(5)
                        : card.key;
                      void executeAf(
                        `abort-${card.key}`,
                        "abort",
                        { project: projectId, card: cardId },
                        "정리 다시 하기를 요청했습니다.",
                      );
                    }
                  }}
                >
                  <RefreshCw className="mr-1 size-3" />
                  정리 다시 하기
                </Button>
              )}

              {Boolean(card.origin?.startsWith("card:")) && (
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
                        card: card.origin?.slice("card:".length) ?? "",
                      },
                      "작업을 이 호스트에 연결했습니다.",
                    )
                  }
                >
                  <Pin className="mr-1 size-3" />
                  여기에 붙이기
                </Button>
              )}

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
                  const actionKey = `${card.run}-${index}-${actOp}-${actLabel}-${(act.argv as string[] | undefined)?.join("_") || act.question || act.delta || ""}`;
                  if (actOp === "approve") {
                    return (
                      <Button
                        key={actionKey}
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
                        key={actionKey}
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
                    const question = typeof act.question === "string" ? act.question : undefined;
                    return (
                      <div key={actionKey} className="flex flex-col gap-1.5 w-full pt-1">
                        {question && (
                          <span className="text-2xs font-medium text-foreground">{question}</span>
                        )}
                        <div className="flex flex-wrap items-center gap-1">
                          {choices
                            .map((c, cIdx) => ({
                              key: `${actionKey}-${cIdx}-${c.label}`,
                              label: c.label,
                              choiceIndex: cIdx,
                            }))
                            .map((c) => (
                              <Button
                                key={c.key}
                                size="sm"
                                variant="outline"
                                disabled={Boolean(busyAction)}
                                data-testid={`af-action-decide-${index}-${c.label}`}
                                onClick={() =>
                                  void executeAf(
                                    `act-${card.run}-${index}-${c.choiceIndex}-${c.label}`,
                                    "act",
                                    {
                                      project: projectId,
                                      run: card.run,
                                      op: "decide",
                                      index,
                                      choice: c.choiceIndex,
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
                      </div>
                    );
                  }
                  return null;
                })}
            </div>
          </div>
        );
      })}

      {renderStartDialog()}
    </div>
  );
}
