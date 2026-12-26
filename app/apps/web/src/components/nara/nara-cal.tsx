import { cn } from "@/lib/utils";

export type NaraCalDayTone = "none" | "today" | "running" | "waiting" | "failed" | "done";

export interface NaraCalDay {
  key: string;
  label: string;
  tone?: NaraCalDayTone;
  onSelect?: () => void;
}

export interface NaraCalItem {
  id: string;
  title: string;
  timeLabel: string;
  recipient?: string;
  statusLabel?: string;
  tone?: Exclude<NaraCalDayTone, "none">;
  holdReason?: string;
  onSelect?: () => void;
}

const WEEKDAYS = ["일", "월", "화", "수", "목", "금", "토"] as const;

export function NaraCal({
  days,
  items,
  emptyText = "예약이 없어요.",
  className,
}: {
  days: readonly NaraCalDay[];
  items: readonly NaraCalItem[];
  emptyText?: string;
  className?: string;
}) {
  return (
    <div data-part="cal" className={cn("space-y-3", className)}>
      <div className="grid grid-cols-7 gap-1 text-center text-[length:var(--t-2xs)]">
        {WEEKDAYS.map((day) => (
          <span key={day} className="text-[var(--fg4)]">
            {day}
          </span>
        ))}
        {days.map((day) => (
          <button
            key={day.key}
            type="button"
            onClick={day.onSelect}
            data-cal-tone={day.tone ?? "none"}
            className={cn(
              "nara-focus-inset relative grid h-9 place-items-center rounded-[var(--r-md)] text-[length:var(--t-ui)] tabular-nums",
              day.tone === "today"
                ? "bg-[var(--action)] font-semibold text-[var(--action-ink)]"
                : day.tone === "done"
                  ? "text-[var(--fg3)]"
                  : "text-[var(--fg2)] hover:bg-[var(--hov)]",
            )}
          >
            <span>{day.label}</span>
            {(day.tone === "waiting" || day.tone === "failed" || day.tone === "running") && (
              <i
                aria-hidden="true"
                className={cn(
                  "absolute bottom-1 size-1.5 rounded-[var(--r-pill)]",
                  day.tone === "waiting" && "bg-[var(--needs)]",
                  day.tone === "failed" && "bg-[var(--failed)]",
                  day.tone === "running" && "bg-[var(--fg)]",
                )}
              />
            )}
          </button>
        ))}
      </div>
      {items.length === 0 ? (
        <p className="px-2 text-[length:var(--t-ui)] text-[var(--fg3)]">{emptyText}</p>
      ) : (
        <div className="space-y-1">
          {items.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={item.onSelect}
              className="nara-row min-h-10 gap-2 px-2 py-1.5"
            >
              <time className="w-12 shrink-0 text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
                {item.timeLabel}
              </time>
              <span className="min-w-0 flex-1">
                <b
                  className={cn(
                    "block truncate font-medium",
                    item.tone === "done" && "text-[var(--fg3)]",
                  )}
                >
                  {item.title}
                </b>
                {(item.recipient || item.holdReason) && (
                  <small className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    {[item.recipient, item.holdReason].filter(Boolean).join(" · ")}
                  </small>
                )}
              </span>
              {item.statusLabel && (
                <em
                  className={cn(
                    "shrink-0 text-[length:var(--t-2xs)] not-italic",
                    item.tone === "failed" ? "text-[var(--failed)]" : "text-[var(--fg3)]",
                  )}
                >
                  {item.statusLabel}
                </em>
              )}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
