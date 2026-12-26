import { cn } from "@/lib/utils";

export type NaraSentStatus =
  | "queued"
  | "sent"
  | "delivered"
  | "seen"
  | "failed"
  | "unknown"
  | "recalled";

export interface NaraSentItem {
  id: string;
  recipient: string;
  subject: string;
  status: NaraSentStatus;
  timeLabel: string;
  reason?: string;
  recallable?: boolean;
  onCancel?: () => void;
  onRecall?: () => void;
  onResend?: () => void;
}

const STATUS_LABELS: Record<NaraSentStatus, string> = {
  queued: "보내기 전",
  sent: "보냄",
  delivered: "받음",
  seen: "봄",
  failed: "못 보냄",
  unknown: "모름",
  recalled: "거둬들임",
};

export function NaraSent({
  items,
  offline = false,
  emptyText = "아직 보낸 것이 없어요.",
  className,
}: {
  items: readonly NaraSentItem[];
  offline?: boolean;
  emptyText?: string;
  className?: string;
}) {
  if (items.length === 0) {
    return (
      <p
        data-part="sent"
        data-state="empty"
        className={cn("p-2 text-[length:var(--t-ui)] text-[var(--fg3)]", className)}
      >
        {emptyText}
      </p>
    );
  }

  return (
    <div data-part="sent" className={cn("flex flex-col divide-y divide-[var(--line)]", className)}>
      {items.map((item) => (
        <div
          key={item.id}
          data-sent-status={item.status}
          className="flex items-center gap-3 py-2.5"
        >
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <b className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                {item.recipient}
              </b>
              <span
                className={cn(
                  "shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)]",
                  item.status === "failed" ? "text-[var(--failed)]" : "text-[var(--fg3)]",
                )}
              >
                {STATUS_LABELS[item.status]}
              </span>
              <time className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
                {item.timeLabel}
              </time>
            </div>
            <p className="truncate text-[length:var(--t-ui)] text-[var(--fg3)]">{item.subject}</p>
            {item.reason && (
              <p className="text-[length:var(--t-2xs)] text-[var(--failed)]">{item.reason}</p>
            )}
            {item.recallable === false && item.status !== "queued" && (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg4)]">거둬들일 수 없어요</p>
            )}
          </div>
          {item.status === "queued" && item.onCancel && (
            <button
              type="button"
              disabled={offline}
              onClick={item.onCancel}
              className="nara-focus-inset shrink-0 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 py-1 text-[length:var(--t-2xs)] text-[var(--fg)] disabled:opacity-40"
            >
              취소
            </button>
          )}
          {item.status !== "queued" &&
            item.status !== "recalled" &&
            item.status !== "unknown" &&
            item.recallable !== false &&
            item.onRecall && (
              <button
                type="button"
                disabled={offline}
                onClick={item.onRecall}
                data-testid={`nara-sent-recall-${item.id}`}
                className="nara-focus-inset shrink-0 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 py-1 text-[length:var(--t-2xs)] text-[var(--fg)] disabled:opacity-40"
              >
                거둬들이기
              </button>
            )}
          {item.status === "failed" && item.onResend && (
            <button
              type="button"
              disabled={offline}
              data-testid={`nara-sent-resend-${item.id}`}
              onClick={item.onResend}
              className="nara-focus-inset shrink-0 rounded-[var(--r-md)] bg-[var(--s3)] px-2.5 py-1 text-[length:var(--t-2xs)] text-[var(--fg)] disabled:opacity-40"
            >
              새 버전 보내기
            </button>
          )}
        </div>
      ))}
    </div>
  );
}
