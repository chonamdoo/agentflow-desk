import type { RateLimitsResponse, RateLimitWindow } from "@codeden/contracts";
import { AlertTriangle, Gauge, OctagonX } from "lucide-react";
import { ProviderMark } from "@/components/common/bits";
import { NaraNum } from "@/components/nara";
import { Meter } from "@/components/ui/design-system";
import { ago, until } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { resolveProviderDisplayName } from "./format";

type Tone = "ok" | "warning" | "limited" | "stale";

function toneOf(w: RateLimitWindow, warnPercent: number): Tone {
  if (w.stale || w.status === "stale" || w.status === "expired") return "stale";
  if (
    w.status === "limited" ||
    w.status === "restricted" ||
    (w.usedPercent !== null && w.usedPercent >= 100)
  ) {
    return "limited";
  }
  if (w.status === "warning" || (w.usedPercent !== null && w.usedPercent >= warnPercent)) {
    return "warning";
  }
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
  restricted: "Restricted",
  stale: "Stale reading",
  expired: "Expired",
  unknown: "Status unknown",
};

function headline(w: RateLimitWindow, tone: Tone): string {
  if (tone === "stale") return w.status === "expired" ? "Expired" : "reset since";
  if (w.usedPercent === null) return STATUS_TEXT[w.status];
  if (tone === "limited") return w.status === "restricted" ? "Restricted" : "Limit reached";
  return `${usedText(w.usedPercent)} used`;
}

function WindowMeter({ w, warnPercent }: { w: RateLimitWindow; warnPercent: number }) {
  const { lang, t } = useI18n();
  const tone = toneOf(w, warnPercent);
  const used = w.usedPercent;
  const asOf = (used !== null ? w.usedPercentAt : null) ?? w.observedAt;
  const meterValue = used === null ? 0 : tone === "stale" ? 0 : Math.max(used, used > 0 ? 2 : 0);
  const showMeasuredValue = used !== null && tone !== "stale";
  const displayValue = showMeasuredValue ? usedText(used) : headline(w, tone);
  const showAlertBadge = tone === "limited" || (tone === "warning" && showMeasuredValue);
  const badgeText = !showMeasuredValue
    ? null
    : tone === "limited"
      ? w.status === "restricted"
        ? "Restricted"
        : "Limit reached"
      : "Close to the limit";
  return (
    <div className="space-y-1.5" data-testid="limit-window" data-tone={tone}>
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1" title={new Date(asOf).toLocaleString()}>
          <NaraNum
            label={w.label}
            value={displayValue}
            compareLabel={
              w.resetsAt
                ? tone === "stale"
                  ? t("time.resetDone", { time: ago(w.resetsAt, lang) })
                  : t("time.resetNext", { time: until(w.resetsAt, lang) })
                : t("time.resetUnknown")
            }
            measuredAt={t("time.asOf", { ago: ago(asOf, lang) })}
            state={tone === "stale" ? "offline" : "ready"}
            className={
              tone === "stale"
                ? "opacity-65"
                : tone === "limited" && !showMeasuredValue
                  ? "[&_b]:text-[var(--failed)]"
                  : undefined
            }
          />
        </div>
        {showAlertBadge && (
          <span
            className={cn(
              "inline-flex shrink-0 items-center gap-1 pt-0.5 font-mono text-[length:var(--t-2xs)] font-semibold tabular-nums",
              tone === "limited" ? "text-[var(--failed)]" : "text-[var(--needs)]",
            )}
          >
            {tone === "warning" && <AlertTriangle className="size-3 text-[var(--needs)]" />}
            {tone === "limited" && <OctagonX className="size-3 text-[var(--failed)]" />}
            {badgeText}
          </span>
        )}
      </div>
      {used !== null && (
        <Meter
          value={Math.round(meterValue)}
          max={100}
          tone={METER_TONE[tone]}
          aria-label={`${w.label} used`}
        />
      )}
    </div>
  );
}

interface AccountWindowGroup {
  key: string;
  provider: RateLimitWindow["provider"];
  accountId: string;
  accountLabel: string | null;
  windows: RateLimitWindow[];
}

function groupRateLimitWindows(windows: readonly RateLimitWindow[]): AccountWindowGroup[] {
  const byKey = new Map<string, AccountWindowGroup>();
  for (const w of windows) {
    const accountId = w.accountId ?? "";
    const key = `${w.provider}:${accountId}`;
    const trimmedLabel = w.accountLabel?.trim() || null;
    const existing = byKey.get(key);
    if (existing) {
      existing.windows.push(w);
      if (!existing.accountLabel && trimmedLabel) {
        existing.accountLabel = trimmedLabel;
      }
    } else {
      byKey.set(key, {
        key,
        provider: w.provider,
        accountId,
        accountLabel: trimmedLabel,
        windows: [w],
      });
    }
  }
  return [...byKey.values()];
}

function formatAccountHeading(
  group: AccountWindowGroup,
  multiAccount: boolean,
  providers: readonly { readonly id: string; readonly displayName?: string }[],
): string {
  const providerName = resolveProviderDisplayName(group.provider, providers);
  if (group.accountLabel) {
    return group.accountLabel.startsWith(providerName)
      ? group.accountLabel
      : `${providerName} · ${group.accountLabel}`;
  }
  const hasExplicitId = group.accountId.length > 0 && !group.accountId.startsWith("default:");
  if (multiAccount || hasExplicitId) {
    return `${providerName} · ${group.accountId || "default"}`;
  }
  return providerName;
}

export function RateLimitMeters({ data }: { data: RateLimitsResponse | undefined }) {
  const providers = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const windows = data?.windows ?? [];
  const groups = groupRateLimitWindows(windows);
  if (!data || groups.length === 0) {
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
  const accountsPerProvider = new Map<string, number>();
  for (const group of groups) {
    accountsPerProvider.set(group.provider, (accountsPerProvider.get(group.provider) ?? 0) + 1);
  }
  return (
    <div className="space-y-3" data-testid="rate-limit-meters">
      <div className="grid grid-cols-[minmax(0,1fr)] gap-3.5 md:grid-cols-2">
        {groups.map((group) => {
          const billing = data.billing[group.provider];
          const multiAccount = (accountsPerProvider.get(group.provider) ?? 0) > 1;
          return (
            <div
              key={group.key}
              data-testid="rate-limit-account-card"
              className="space-y-4 rounded-[var(--r-lg)] bg-[var(--card)] p-5 shadow-[var(--lift-1)]"
            >
              <div className="flex items-center gap-2">
                <ProviderMark provider={group.provider} className="size-5 text-[10px]" />
                <span className="t-ui font-semibold text-fg">
                  {formatAccountHeading(group, multiAccount, providers)}
                </span>
                <span className="chip ml-auto px-2.5 py-0.5 text-3xs">
                  {billing === "subscription"
                    ? "Subscription login"
                    : billing === "api"
                      ? "API key"
                      : "Login type unknown"}
                </span>
              </div>
              {group.windows.map((w) => (
                <WindowMeter
                  key={`${w.provider}:${w.accountId ?? ""}:${w.windowId}`}
                  w={w}
                  warnPercent={data.warnPercent}
                />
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
