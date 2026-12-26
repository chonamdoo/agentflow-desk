import { cn } from "@/lib/utils";

export type NaraNumState = "ready" | "empty" | "loading" | "failed" | "offline";

export function NaraNum({
  label,
  value,
  unit,
  compareLabel,
  limitPercent,
  measuredAt,
  unreliable = false,
  manualAuthor,
  state = "ready",
  className,
}: {
  label: string;
  value?: number | string | null;
  unit?: string;
  compareLabel?: string;
  limitPercent?: number;
  measuredAt?: string;
  unreliable?: boolean;
  manualAuthor?: string;
  state?: NaraNumState;
  className?: string;
}) {
  return (
    <div data-part="num" data-state={state} className={cn("min-w-0", className)}>
      <small className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">{label}</small>
      {state === "loading" ? (
        <span
          className="mt-1 block h-7 w-24 rounded-[var(--r-sm)] bg-[var(--s2)]"
          aria-busy="true"
        />
      ) : state === "failed" ? (
        <p
          data-testid="nara-num-failed"
          className="mt-1 text-[length:var(--t-ui)] text-[var(--failed)]"
        >
          값을 받지 못했어요
        </p>
      ) : state === "empty" || value === null || value === undefined ? (
        <p className="mt-1 text-[length:var(--t-ui)] text-[var(--fg3)]">아직 값이 없어요</p>
      ) : (
        <b className="block text-[length:var(--t-hero)] font-semibold leading-tight tracking-tight text-[var(--fg)] tabular-nums">
          {value}
          {unit && (
            <span className="ml-1 text-[length:var(--t-ui)] font-normal text-[var(--fg3)]">
              {unit}
            </span>
          )}
        </b>
      )}
      {typeof limitPercent === "number" && state !== "failed" && (
        <div className="mt-2 h-1 overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]">
          <div
            className="h-full bg-[var(--fg2)]"
            style={{ width: `${Math.min(100, Math.max(0, limitPercent))}%` }}
          />
        </div>
      )}
      <div className="mt-1 flex flex-wrap items-center gap-x-2 text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
        {compareLabel && <span>{compareLabel}</span>}
        {measuredAt && <span>{measuredAt}</span>}
        {unreliable && <span className="text-[var(--failed)]">믿을 수 없는 값</span>}
        {manualAuthor && <span>직접 입력 · {manualAuthor}</span>}
      </div>
    </div>
  );
}
