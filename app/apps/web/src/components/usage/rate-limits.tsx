import type { RateLimitsResponse, RateLimitWindow } from "@codeden/contracts";
import { AlertTriangle, Gauge, OctagonX } from "lucide-react";
import { ProviderMark } from "@/components/common/bits";
import { Meter } from "@/components/ui/design-system";
import { ago, until } from "@/lib/format";
import { cn } from "@/lib/utils";
import { PROVIDER_NAMES } from "./format";

type Tone = "ok" | "warning" | "limited" | "stale";

function toneOf(w: RateLimitWindow, warnPercent: number): Tone {
  if (w.stale) return "stale";
  if (w.status === "limited" || (w.usedPercent ?? 0) >= 100) return "limited";
  if (w.status === "warning" || (w.usedPercent ?? 0) >= warnPercent) return "warning";
  return "ok";
}

const METER_TONE = {
  ok: "done",
  warning: "needs",
  limited: "failed",
  stale: "idle",
} as const;

export function usedText(p: number | null): string {
  if (p === null) return "—";
  if (p > 0 && p < 1) return "<1%";
  return `${Math.round(p)}%`;
}

const STATUS_TEXT: Record<RateLimitWindow["status"], string> = {
  ok: "Within limit",
  warning: "Close to the limit",
  limited: "Limit reached",
};

function headline(w: RateLimitWindow, tone: Tone): string {
  if (tone === "stale") return "reset since";
  if (w.usedPercent === null) return STATUS_TEXT[w.status];
  return tone === "limited" ? "Limit reached" : `${usedText(w.usedPercent)} used`;
}

function WindowMeter({ w, warnPercent }: { w: RateLimitWindow; warnPercent: number }) {
  const tone = toneOf(w, warnPercent);
  const used = w.usedPercent;
  const asOf = (used !== null ? w.usedPercentAt : null) ?? w.observedAt;
  const meterValue = used === null ? 0 : tone === "stale" ? 0 : Math.max(used, used > 0 ? 2 : 0);
  return (
    <div className="space-y-1.5" data-testid="limit-window" data-tone={tone}>
      <div className="flex items-baseline justify-between gap-2 text-xs">
        <span className="font-medium text-fg2">{w.label}</span>
        <span
          className={cn(
            "inline-flex items-center gap-1 font-mono tabular-nums",
            tone === "limited"
              ? "font-semibold text-[var(--failed)]"
              : tone === "warning"
                ? "font-semibold text-[var(--needs)]"
                : tone === "stale"
                  ? "text-fg4"
                  : "text-fg3",
          )}
        >
          {tone === "warning" && <AlertTriangle className="size-3 text-[var(--needs)]" />}
          {tone === "limited" && <OctagonX className="size-3 text-[var(--failed)]" />}
          {headline(w, tone)}
        </span>
      </div>
      {used !== null && (
        <Meter
          value={Math.round(meterValue)}
          max={100}
          tone={METER_TONE[tone]}
          aria-label={`${w.label} used`}
        />
      )}
      <div className="flex justify-between gap-2 text-3xs text-fg4">
        <span>
          {w.resetsAt
            ? tone === "stale"
              ? `Reset ${ago(w.resetsAt)}`
              : `Resets ${until(w.resetsAt)}`
            : "Reset time not reported"}
        </span>
        <span title={new Date(asOf).toLocaleString()}>as of {ago(asOf)}</span>
      </div>
    </div>
  );
}

export function RateLimitMeters({ data }: { data: RateLimitsResponse | undefined }) {
  const windows = data?.windows ?? [];
  const providers = [...new Set(windows.map((w) => w.provider))];
  if (!data || providers.length === 0) {
    return (
      <div className="well flex items-start gap-3 border-dashed p-4 text-xs text-fg3">
        <Gauge className="mt-0.5 size-4 shrink-0 text-fg4" />
        <p>
          No limit readings yet. Claude reports its 5-hour and weekly windows while it runs, and
          Codex sends a snapshot with each turn, so they appear after the next session. API keys pay
          per token and have no such windows.
        </p>
      </div>
    );
  }
  return (
    <div className="space-y-3" data-testid="rate-limit-meters">
      <div className="grid grid-cols-[minmax(0,1fr)] gap-3.5 md:grid-cols-2">
        {providers.map((provider) => {
          const billing = data.billing[provider];
          return (
            <div key={provider} className="card space-y-4 p-5">
              <div className="flex items-center gap-2">
                <ProviderMark provider={provider} className="size-5 text-[10px]" />
                <span className="t-ui font-semibold text-fg">
                  {PROVIDER_NAMES[provider] ?? provider}
                </span>
                <span className="chip ml-auto px-2.5 py-0.5 text-3xs">
                  {billing === "subscription"
                    ? "Subscription login"
                    : billing === "api"
                      ? "API key"
                      : "Login type unknown"}
                </span>
              </div>
              {windows
                .filter((w) => w.provider === provider)
                .map((w) => (
                  <WindowMeter key={w.windowId} w={w} warnPercent={data.warnPercent} />
                ))}
            </div>
          );
        })}
      </div>
      <p className="max-w-[72ch] text-2xs text-fg3">
        No bar is drawn when a provider does not report a percentage; an empty bar reads as 0% used
        when usage is unknown.
      </p>
    </div>
  );
}
