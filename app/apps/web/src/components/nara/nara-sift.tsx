import { ChevronLeft, ChevronRight } from "lucide-react";
import type { ReactNode } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export interface NaraSiftItem {
  id: string;
  title: string;
  summary?: string;
  aiGuess?: string;
  reason?: string;
  decision?: string;
  preview?: ReactNode;
}

export function NaraSift({
  items,
  activeIndex,
  onActiveIndexChange,
  onDecide,
  onBulkApply,
  offline = false,
  emptyText,
  className,
}: {
  items: readonly NaraSiftItem[];
  activeIndex: number;
  onActiveIndexChange: (next: number) => void;
  onDecide: (id: string, decision: string) => void;
  onBulkApply?: () => void;
  offline?: boolean;
  emptyText?: string;
  className?: string;
}) {
  const { t } = useI18n();
  const resolvedEmpty = emptyText ?? t("nara.sift.empty");

  if (items.length === 0) {
    return (
      <div
        data-part="sift"
        data-state="empty"
        className={cn(
          "rounded-[var(--r-lg)] bg-[var(--card)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]",
          className,
        )}
      >
        {resolvedEmpty}
      </div>
    );
  }

  const safeIndex = Math.min(Math.max(0, activeIndex), items.length - 1);
  const current = items[safeIndex];
  const remainingCount = items.filter((item) => !item.decision).length;
  const choices = [
    { key: "pick", label: t("nara.sift.pick") },
    { key: "defer", label: t("nara.sift.defer") },
    { key: "skip", label: t("nara.sift.skip") },
  ] as const;

  return (
    <section
      data-part="sift"
      data-remaining={remainingCount}
      data-offline={offline ? "true" : undefined}
      className={cn("rounded-[var(--r-xl)] bg-[var(--card)] p-4 shadow-[var(--lift-2)]", className)}
    >
      <div className="mb-3 flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
        <b data-testid="nara-sift-remaining" className="font-medium">
          {t("nara.sift.remaining", { remaining: remainingCount, total: items.length })}
        </b>
        <div className="flex items-center gap-1">
          <button
            type="button"
            disabled={safeIndex <= 0}
            aria-label={t("nara.sift.prev")}
            onClick={() => onActiveIndexChange(safeIndex - 1)}
            className="nara-focus-inset grid size-7 place-items-center rounded-[var(--r-sm)] hover:bg-[var(--hov)] disabled:opacity-40"
          >
            <ChevronLeft className="size-3.5" aria-hidden="true" />
          </button>
          <span>
            {safeIndex + 1}/{items.length}
          </span>
          <button
            type="button"
            disabled={safeIndex >= items.length - 1}
            aria-label={t("nara.sift.next")}
            onClick={() => onActiveIndexChange(safeIndex + 1)}
            className="nara-focus-inset grid size-7 place-items-center rounded-[var(--r-sm)] hover:bg-[var(--hov)] disabled:opacity-40"
          >
            <ChevronRight className="size-3.5" aria-hidden="true" />
          </button>
        </div>
      </div>
      {current && (
        <div className="space-y-2">
          {current.preview && (
            <div className="overflow-hidden rounded-[var(--r-md)] bg-[var(--sunk)]">
              {current.preview}
            </div>
          )}
          <div className="flex items-center gap-2">
            <h3 className="min-w-0 flex-1 truncate text-[length:var(--t-h2)] font-semibold text-[var(--fg)]">
              {current.title}
            </h3>
            {current.aiGuess && (
              <span
                data-testid="nara-sift-ai-guess"
                className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                {t("nara.sift.guess", { guess: current.aiGuess })}
              </span>
            )}
          </div>
          {current.reason && (
            <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">{current.reason}</p>
          )}
          {current.summary && (
            <p className="text-[length:var(--t-body)] text-[var(--fg2)]">{current.summary}</p>
          )}
          <div className="flex gap-2 pt-2">
            {choices.map((choice) => (
              <button
                key={choice.key}
                type="button"
                onClick={() => onDecide(current.id, choice.label)}
                className={cn(
                  "nara-focus-inset flex-1 rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-ui)] font-medium",
                  current.decision === choice.label
                    ? "bg-[var(--sel)] text-[var(--fg)]"
                    : "bg-[var(--s2)] text-[var(--fg2)] hover:bg-[var(--s3)]",
                )}
              >
                {choice.label}
              </button>
            ))}
          </div>
        </div>
      )}
      {onBulkApply && (
        <div className="mt-3 flex items-center justify-between gap-2 border-t border-[var(--line)] pt-3">
          <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {offline ? t("nara.sift.offlineHint") : t("nara.sift.bulkHint")}
          </span>
          <button
            type="button"
            disabled={offline}
            onClick={onBulkApply}
            className="nara-focus-inset rounded-[var(--r-md)] bg-[var(--action)] px-3 py-1.5 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:opacity-40"
          >
            {t("nara.sift.send")}
          </button>
        </div>
      )}
    </section>
  );
}
