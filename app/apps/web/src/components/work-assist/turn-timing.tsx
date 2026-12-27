import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import type { TurnTiming } from "@/lib/api/work-assist-api";
import { useI18n } from "@/lib/i18n";

const RETRY_MS = 3000;
const MAX_READS = 5;

export function useTurnTiming(sessionId: string, turnId: string): TurnTiming | null {
  const client = useClient();
  const { data } = useQuery({
    queryKey: ["turn-timing", sessionId, turnId],
    queryFn: () => client.workAssist.getTurnTiming(sessionId),
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
    refetchInterval: ({ state }) => {
      const settled =
        state.data?.turnId === turnId && state.data.startedAtSource === "agent.turn.started";
      return settled || state.dataUpdateCount + state.errorUpdateCount >= MAX_READS
        ? false
        : RETRY_MS;
    },
  });
  return data?.turnId === turnId ? data : null;
}

function duration(ms: number, t: ReturnType<typeof useI18n>["t"]): string {
  const seconds = Math.round(ms / 1000);
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes === 0) return t("workAssist.time.seconds", { seconds: rest });
  if (rest === 0) return t("workAssist.time.minutes", { minutes });
  return t("workAssist.time.minutesSeconds", { minutes, seconds: rest });
}

export function TurnTimingLimits({ timing }: { timing: TurnTiming | null }) {
  const { t } = useI18n();
  if (!timing || timing.budgetMs === null) return null;
  const quiet = timing.inactivityBudgetMs;
  return (
    <p data-testid="turn-timing" className="mt-1 break-words px-1 t-2xs text-fg3">
      {t("workAssist.time.limit", { duration: duration(timing.budgetMs, t) })}
      {quiet !== null && quiet < timing.budgetMs
        ? ` · ${t("workAssist.time.quiet", { duration: duration(quiet, t) })}`
        : null}
    </p>
  );
}
