import { Download, RotateCcw } from "lucide-react";
import { cn } from "@/lib/utils";

export interface NaraHistEntry {
  id: string;
  timeLabel: string;
  change: string;
  actor: string;
  reason?: string;
  revertWindowLabel?: string;
  cannotRevertReason?: string;
  reverted?: boolean;
  externalSent?: boolean;
  onRevert?: () => void;
  onOpenSent?: () => void;
}

export function NaraHist({
  entries,
  auditOnly = false,
  onExportAudit,
  offline = false,
  emptyText = "아직 바뀐 것이 없어요.",
  className,
}: {
  entries: readonly NaraHistEntry[];
  auditOnly?: boolean;
  onExportAudit?: () => void;
  offline?: boolean;
  emptyText?: string;
  className?: string;
}) {
  if (entries.length === 0) {
    return (
      <p
        data-part="hist"
        data-state="empty"
        className={cn("p-2 text-[length:var(--t-ui)] text-[var(--fg3)]", className)}
      >
        {emptyText}
      </p>
    );
  }

  return (
    <div data-part="hist" className={cn("space-y-2", className)}>
      {auditOnly && onExportAudit && (
        <div className="flex justify-end">
          <button
            type="button"
            onClick={onExportAudit}
            className="nara-focus-inset inline-flex items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-1.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg)]"
          >
            <Download className="size-3.5" aria-hidden="true" />
            <span>기록 내려받기</span>
          </button>
        </div>
      )}
      <div className="divide-y divide-[var(--line)]">
        {entries.map((entry) => (
          <div key={entry.id} className="flex items-start gap-3 py-2.5">
            <time className="w-14 shrink-0 text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
              {entry.timeLabel}
            </time>
            <div className="min-w-0 flex-1">
              <b className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                {entry.change}
              </b>
              <small className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {entry.actor}
                {entry.reason ? ` · ${entry.reason}` : ""}
                {entry.revertWindowLabel ? ` · ${entry.revertWindowLabel}` : ""}
              </small>
              {entry.cannotRevertReason && (
                <small
                  data-testid={`nara-hist-locked-${entry.id}`}
                  className="block text-[length:var(--t-2xs)] text-[var(--fg4)]"
                >
                  {entry.cannotRevertReason}
                </small>
              )}
            </div>
            {entry.reverted ? (
              <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg4)]">되돌림</span>
            ) : entry.externalSent && entry.onOpenSent ? (
              <button
                type="button"
                onClick={entry.onOpenSent}
                className="nara-focus-inset shrink-0 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 py-1 text-[length:var(--t-2xs)] text-[var(--fg)]"
              >
                보낸 것으로 가기
              </button>
            ) : !auditOnly && !entry.cannotRevertReason && entry.onRevert ? (
              <button
                type="button"
                disabled={offline}
                onClick={entry.onRevert}
                className="nara-focus-inset inline-flex shrink-0 items-center gap-1 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 py-1 text-[length:var(--t-2xs)] text-[var(--fg)] disabled:opacity-40"
              >
                <RotateCcw className="size-3" aria-hidden="true" />
                <span>되돌리기</span>
              </button>
            ) : null}
          </div>
        ))}
      </div>
    </div>
  );
}
