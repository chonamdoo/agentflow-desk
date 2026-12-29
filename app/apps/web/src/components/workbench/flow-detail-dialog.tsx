import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp } from "lucide-react";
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
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import {
  isDefaultHumanFlowName,
  mapFlowStatusToState,
  type SessionFlowStep,
  sessionFlowKey,
  updateSessionFlow,
} from "./overview-api";

export function FlowDetailDialog({
  open,
  sessionId,
  steps,
  editable = true,
  onOpenChange,
}: {
  open: boolean;
  sessionId: string;
  steps: readonly SessionFlowStep[];
  editable?: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const queryClient = useQueryClient();
  const latestStatusById = new Map(steps.map((step) => [step.id, step.status]));
  const [draftSteps, setDraftSteps] = useState<SessionFlowStep[]>(() =>
    steps.map((step) => ({ ...step })),
  );

  const mutation = useMutation({
    mutationFn: (nextSteps: readonly SessionFlowStep[]) => updateSessionFlow(sessionId, nextSteps),
    onSuccess: (updated) => {
      queryClient.setQueryData(sessionFlowKey(sessionId), updated);
      onOpenChange(false);
    },
    onError: (error: unknown) => {
      toast.error(locale === "ko" ? "진행 순서를 저장하지 못했어요." : "Could not save flow.", {
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });

  const moveStep = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= draftSteps.length) return;
    setDraftSteps((prev) => {
      const next = prev.slice();
      const current = next[index];
      const swap = next[target];
      if (!current || !swap) return prev;
      next[index] = swap;
      next[target] = current;
      return next;
    });
  };

  const updateOwner = (id: string, ownerName: string) => {
    setDraftSteps((prev) =>
      prev.map((step) => (step.id === id ? { ...step, ownerName, providerId: null } : step)),
    );
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent data-testid="flow-detail-dialog" className="max-w-md">
        <DialogHeader>
          <DialogTitle>{locale === "ko" ? "진행 흐름" : "Progress flow"}</DialogTitle>
          <DialogDescription>
            {locale === "ko"
              ? "단계 순서와 맡은 이를 확인하고 바꿀 수 있어요."
              : "Inspect and adjust step order and owners."}
          </DialogDescription>
        </DialogHeader>
        <ol className="flex flex-col gap-[var(--s2u)]">
          {draftSteps.map((step, index) => {
            const status = latestStatusById.get(step.id) ?? step.status;
            const state = mapFlowStatusToState(status);
            const isHuman = step.ownerKind === "human";
            const ownerDisplay =
              isHuman && isDefaultHumanFlowName(step.ownerName)
                ? locale === "ko"
                  ? "나"
                  : "Me"
                : step.ownerName;
            return (
              <li
                key={step.id}
                data-testid={`flow-detail-step-${step.id}`}
                data-state={state}
                className="flex items-center gap-[var(--s2u)] rounded-[var(--r-md)] bg-[var(--s2)] px-[var(--s2u)] py-[var(--s2u)]"
              >
                <span
                  aria-hidden="true"
                  className={cn(
                    "size-2 shrink-0 rounded-full bg-[var(--fg4)]",
                    state === "ok" && "bg-[var(--done)]",
                    state === "now" && "bg-[var(--fg)]",
                    state === "mine" && "bg-[var(--needs)]",
                    state === "bad" && "bg-[var(--failed)]",
                  )}
                />
                <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] text-[var(--fg)]">
                  {step.label}
                </span>
                {status === "waiting_human" && (
                  <span className="shrink-0 text-[length:var(--t-3xs)] text-[var(--needs)]">
                    {locale === "ko" ? "사람 확인 대기" : "Waiting for you"}
                  </span>
                )}
                {editable ? (
                  <Input
                    aria-label={locale === "ko" ? `${step.label} 맡은 이` : `${step.label} owner`}
                    data-testid={`flow-owner-input-${step.id}`}
                    value={step.ownerName}
                    onChange={(event) => updateOwner(step.id, event.target.value)}
                    className="h-8 w-28 text-[length:var(--t-2xs)]"
                  />
                ) : (
                  <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg2)]">
                    {ownerDisplay}
                  </span>
                )}
                {editable && (
                  <div className="flex shrink-0 items-center gap-0.5">
                    <button
                      type="button"
                      aria-label={
                        locale === "ko" ? `${step.label} 위로 이동` : `Move ${step.label} up`
                      }
                      data-testid={`flow-move-up-${step.id}`}
                      disabled={index === 0 || mutation.isPending}
                      onClick={() => moveStep(index, -1)}
                      className="nara-focus-inset grid size-7 place-items-center rounded-[var(--r-sm)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40"
                    >
                      <ArrowUp className="size-3.5" aria-hidden="true" />
                    </button>
                    <button
                      type="button"
                      aria-label={
                        locale === "ko" ? `${step.label} 아래로 이동` : `Move ${step.label} down`
                      }
                      data-testid={`flow-move-down-${step.id}`}
                      disabled={index === draftSteps.length - 1 || mutation.isPending}
                      onClick={() => moveStep(index, 1)}
                      className="nara-focus-inset grid size-7 place-items-center rounded-[var(--r-sm)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40"
                    >
                      <ArrowDown className="size-3.5" aria-hidden="true" />
                    </button>
                  </div>
                )}
              </li>
            );
          })}
        </ol>
        <DialogFooter>
          <Button
            type="button"
            variant="ghost"
            onClick={() => onOpenChange(false)}
            disabled={mutation.isPending}
          >
            {locale === "ko" ? "닫기" : "Close"}
          </Button>
          {editable && (
            <Button
              type="button"
              data-testid="flow-detail-save"
              disabled={
                mutation.isPending || draftSteps.some((step) => step.ownerName.trim().length === 0)
              }
              onClick={() => {
                const cleaned = draftSteps.map((step) => ({
                  ...step,
                  status: latestStatusById.get(step.id) ?? step.status,
                  ownerName: step.ownerName.trim(),
                }));
                mutation.mutate(cleaned);
              }}
            >
              {locale === "ko" ? "저장" : "Save"}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
