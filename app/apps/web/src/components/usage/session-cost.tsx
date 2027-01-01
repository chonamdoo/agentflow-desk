import type { SessionUsage, UsageTotals } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Coins } from "lucide-react";
import { useEffect, useRef } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { t as translateCurrent, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { useTranscriptsStore } from "@/stores/transcripts";
import { usageKeys, useSessionUsage } from "./api";
import { areTokensUnknown, money, percent, tokens } from "./format";

export function useLiveSessionUsage(
  sessionId: string,
  refreshKey?: string,
  conversationId?: string | null,
) {
  const queryClient = useQueryClient();
  const live = useTranscriptsStore((s) => s.byId[sessionId]?.usage);
  const marker = `${live?.inputTokens ?? ""}:${live?.outputTokens ?? ""}:${live?.costUsd ?? ""}:${live?.contextTokens ?? ""}:${live?.contextWindow ?? ""}:${refreshKey ?? ""}`;
  const prevMarkerRef = useRef(marker);
  useEffect(() => {
    if (prevMarkerRef.current === marker) return;
    prevMarkerRef.current = marker;
    void queryClient.invalidateQueries({
      queryKey: usageKeys.session(sessionId, conversationId),
    });
  }, [conversationId, marker, queryClient, sessionId]);
  return useSessionUsage(sessionId, conversationId);
}

function notPriced(u: SessionUsage): boolean {
  return (
    u.totals.costStatus === "unknown" ||
    (u.totals.turns > 0 && u.totals.unpricedTurns === u.totals.turns)
  );
}

function costLabel(u: SessionUsage): string {
  if (notPriced(u)) return translateCurrent("ambient.todayCostUnknown");
  return money(u.totals.costUsd, u.totals.estimatedCostUsd > 0);
}

/** "API-equivalent cost (estimated from list prices)": what kind of figure the cost is (§12.6). */
function costHeading(u: SessionUsage): string {
  if (notPriced(u)) return translateCurrent("usage.cost.notPricedTitle");
  const kind = translateCurrent(
    u.billing === "subscription" ? "usage.cost.apiEquivalent" : "usage.cost.sessionCost",
  );
  const label =
    u.totals.estimatedCostUsd > 0
      ? translateCurrent("usage.cost.estimatedNote", { label: kind })
      : kind;
  return u.totals.unpricedTurns > 0
    ? `${label} · ${translateCurrent("usage.cost.unpricedTurns", { count: u.totals.unpricedTurns })}`
    : label;
}

/**
 * The session's cost for Session details, from the same ledger figures and labels as the header
 * chip: "No usage yet" before the first turn, "Not priced" when no turn could be priced.
 */
export function SessionCostText({
  sessionId,
  conversationId,
}: {
  sessionId: string;
  conversationId?: string | null;
}) {
  const { t } = useI18n();
  const { data } = useLiveSessionUsage(sessionId, undefined, conversationId);
  if (!data) return null;
  if (data.totals.turns === 0 || data.totals.usageStatus === "no_data") {
    return <span>{t("usage.cost.noUsageYet")}</span>;
  }
  const kind = notPriced(data)
    ? ""
    : t(
        data.billing === "subscription"
          ? "usage.cost.apiEquivalentShort"
          : "usage.cost.thisSession",
      );
  return (
    <span data-testid="details-cost" title={costHeading(data)}>
      {costLabel(data)}
      {kind}
    </span>
  );
}

function totalTokensText({ totals, usageComplete }: SessionUsage): string {
  if (areTokensUnknown(totals.totalTokens, totals.unknownTokenTurns)) {
    return translateCurrent("usage.cost.tokensUnknown");
  }
  const count = `${tokens(totals.totalTokens)} tok`;
  return usageComplete === false ? translateCurrent("usage.cost.approximate", { count }) : count;
}

function tokenLines(usage: SessionUsage): string[] {
  const parts = tokenPartLines(usage.totals);
  return usage.usageComplete === false
    ? [...parts, translateCurrent("usage.cost.approximateReason")]
    : parts;
}

function tokenPartLines(totals: UsageTotals): string[] {
  const unknownLine =
    totals.unknownTokenTurns > 0
      ? [translateCurrent("usage.cost.unknownTokenTurns", { count: totals.unknownTokenTurns })]
      : [];
  if (areTokensUnknown(totals.totalTokens, totals.unknownTokenTurns)) return unknownLine;
  return [
    [
      translateCurrent("usage.cost.inputTokens", { count: tokens(totals.inputTokens) }),
      translateCurrent("usage.cost.outputTokens", { count: tokens(totals.displayOutputTokens) }),
    ].join(" · "),
    [
      translateCurrent("usage.cost.cacheReads", { count: tokens(totals.cacheReadTokens) }),
      translateCurrent("usage.cost.cacheWrites", { count: tokens(totals.cacheWriteTokens) }),
    ].join(" · "),
    ...unknownLine,
  ];
}

export function SessionTotalTokensText({
  sessionId,
  conversationId,
}: {
  sessionId: string;
  conversationId?: string | null;
}) {
  const { t: tr } = useI18n();
  const { data } = useLiveSessionUsage(sessionId, undefined, conversationId);
  if (!data || data.totals.turns === 0 || data.totals.usageStatus === "no_data") {
    return null;
  }
  const t = data.totals;
  return (
    <span
      data-testid="details-total-tokens"
      className="tabular-nums"
      title={tokenLines(data).join(" · ")}
    >
      {totalTokensText(data)} · {t.turns}{" "}
      {tr(t.turns === 1 ? "usage.cost.turn" : "usage.cost.turns")}
    </span>
  );
}

/** Cost and tokens chip for the session header, with a breakdown on hover. */
export function SessionCostChip({
  sessionId,
  className,
}: {
  sessionId: string;
  className?: string;
}) {
  const { t: tr } = useI18n();
  const { data } = useLiveSessionUsage(sessionId);
  if (!data || data.totals.turns === 0 || data.totals.usageStatus === "no_data") return null;
  const t = data.totals;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          data-testid="session-cost"
          className={cn(
            "inline-flex h-6 items-center gap-1.5 rounded-full bg-[var(--s2,var(--card))] px-2.5 text-2xs whitespace-nowrap text-muted-foreground tabular-nums shadow-[inset_0_0_0_1px_var(--line,var(--border))]",
            className,
          )}
        >
          <Coins className="size-3 shrink-0" />
          <span className="hidden text-foreground/90 @[32rem]:inline">{costLabel(data)}</span>
          <span className="hidden text-muted-foreground/60 @[32rem]:inline">·</span>
          {totalTokensText(data)}
        </span>
      </TooltipTrigger>
      <TooltipContent className="space-y-1 text-2xs">
        <div className="font-medium">{costHeading(data)}</div>
        {tokenLines(data).map((line) => (
          <div key={line} className="tabular-nums">
            {line}
          </div>
        ))}
        <div className="tabular-nums">
          {tr("usage.cost.cacheHitRate", { turns: t.turns, rate: percent(t.cacheHitRate) })}
        </div>
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * "$0.42 · 38k tokens" for one turn, for the turn footer ("Not priced · 38k tokens" when the
 * turn has no price); null until the turn has usage.
 */
export function useTurnCostText(sessionId: string, turnId: string): string | null {
  const { t } = useI18n();
  const { data } = useSessionUsage(sessionId);
  const turn = data?.turns.find((t) => t.turnId === turnId);
  if (!turn) return null;
  const total = turn.inputTokens + turn.outputTokens + turn.cacheReadTokens + turn.cacheWriteTokens;
  const cost =
    turn.costSource === "unpriced" && total > 0
      ? t("ambient.todayCostUnknown")
      : money(turn.costUsd, turn.costSource === "estimated");
  return t("usage.cost.turnFooter", { cost, tokens: tokens(total) });
}
