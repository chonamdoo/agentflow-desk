import type { ItemOf } from "@codeden/contracts";
import { useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { NaraRow, NaraSheet } from "@/components/nara";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";

let secondTickNow = Date.now();
let secondTickTimer: ReturnType<typeof setInterval> | null = null;
const secondTickListeners = new Set<() => void>();

function subscribeSecondTick(listener: () => void) {
  secondTickListeners.add(listener);
  if (secondTickTimer === null) {
    secondTickNow = Date.now();
    secondTickTimer = setInterval(() => {
      secondTickNow = Date.now();
      for (const notify of secondTickListeners) notify();
    }, 1000);
  }
  return () => {
    secondTickListeners.delete(listener);
    if (secondTickListeners.size === 0 && secondTickTimer !== null) {
      clearInterval(secondTickTimer);
      secondTickTimer = null;
    }
  };
}

function subscribeNoop() {
  return () => undefined;
}

function getSecondTickSnapshot() {
  return secondTickTimer === null ? Date.now() : secondTickNow;
}

function useSheetClock(active: boolean): number {
  const [lastActive, setLastActive] = useState(active);
  const [frozenAt, setFrozenAt] = useState(() => Date.now());
  const liveNow = useSyncExternalStore(
    active ? subscribeSecondTick : subscribeNoop,
    getSecondTickSnapshot,
    getSecondTickSnapshot,
  );
  if (active !== lastActive) {
    setLastActive(active);
    setFrozenAt(active ? Date.now() : secondTickNow);
  }
  return active ? liveNow : frozenAt;
}

function resolveElapsedLabel(
  item: ItemOf<"subagent">,
  startedAt: string | undefined,
  now: number,
  lang: ReturnType<typeof useI18n>["lang"],
): string | null {
  if (typeof item.stats?.durationMs === "number") {
    return duration(Math.max(0, item.stats.durationMs), lang);
  }
  if (item.status !== "in_progress" || !startedAt) return null;
  const startMs = Date.parse(startedAt);
  if (!Number.isFinite(startMs)) return null;
  return duration(Math.max(0, now - startMs), lang);
}

export function SubtasksSheet({
  open,
  subtasks,
  startedAtById,
  onSelect,
  onClose,
}: {
  open: boolean;
  subtasks: readonly ItemOf<"subagent">[];
  startedAtById?: Readonly<Record<string, string>>;
  onSelect: (childThreadId: string) => void;
  onClose: () => void;
}) {
  const { lang, t } = useI18n();
  const connectionLost = useLiveConnectionLost();
  const shouldTick =
    open &&
    !connectionLost &&
    subtasks.some((item) => {
      if (item.status !== "in_progress" || typeof item.stats?.durationMs === "number") {
        return false;
      }
      const startedAt = startedAtById?.[item.id];
      return Boolean(startedAt && Number.isFinite(Date.parse(startedAt)));
    });
  const now = useSheetClock(shouldTick);

  if (!open) return null;
  return createPortal(
    <NaraSheet
      open
      title={t("thread.subtasks", { count: subtasks.length })}
      closeLabel={t("common.close")}
      onClose={onClose}
    >
      <div data-testid="subtasks-sheet" className="flex flex-col gap-[calc(var(--s1u)/2)]">
        {subtasks.map((item) => {
          const statusLabel =
            item.status === "in_progress"
              ? t("status.run.running")
              : t(`status.subagent.${item.status}`);
          const elapsed = resolveElapsedLabel(item, startedAtById?.[item.id], now, lang);
          return (
            <NaraRow
              key={item.id}
              testId="subtask-row"
              title={item.description ?? t("usage.cost.subagentFallback")}
              subtitle={item.agentType ?? undefined}
              state={item.status === "failed" ? "failed" : "default"}
              trailing={
                elapsed ? (
                  <span className="tabular-nums">
                    {statusLabel} · {elapsed}
                  </span>
                ) : (
                  statusLabel
                )
              }
              onSelect={() => onSelect(item.childThreadId)}
            />
          );
        })}
      </div>
    </NaraSheet>,
    document.body,
  );
}
