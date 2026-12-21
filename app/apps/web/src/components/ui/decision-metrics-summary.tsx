import { useQuery } from "@tanstack/react-query";
import { BarChart3 } from "lucide-react";
import { createContext, type ReactNode, useCallback, useContext, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { ApiRequestError, useClient } from "@/lib/api";
import {
  type DecisionMetricsQuery,
  type DecisionMetricsSummary,
  type DecisionMetricsSurface,
  decisionMetricsKeys,
} from "@/lib/api/decision-metrics-api";
import { useI18n } from "@/lib/i18n";

type SurfaceFilter = "all" | DecisionMetricsSurface;
type RangeFilter = "all" | "24h" | "7d" | "30d";

const RANGE_MS: Record<Exclude<RangeFilter, "all">, number> = {
  "24h": 24 * 60 * 60 * 1000,
  "7d": 7 * 24 * 60 * 60 * 1000,
  "30d": 30 * 24 * 60 * 60 * 1000,
};

const SURFACES: readonly SurfaceFilter[] = ["all", "session", "bot", "room"];
const RANGES: readonly RangeFilter[] = ["all", "24h", "7d", "30d"];

function isMetricsDisabledError(error: unknown): boolean {
  return (
    error instanceof ApiRequestError &&
    error.status === 404 &&
    error.code === "decision_metrics_disabled"
  );
}

function formatRatio(value: number | null, noDataLabel: string): string {
  if (value === null) return noDataLabel;
  return `${Math.round(value * 100)}%`;
}

function formatDecimal(value: number | null, noDataLabel: string): string {
  if (value === null) return noDataLabel;
  return value.toFixed(2);
}

function StatTile({
  label,
  value,
  testId,
}: {
  readonly label: string;
  readonly value: string;
  readonly testId?: string;
}) {
  return (
    <div
      data-testid={testId}
      className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s2_5u)]"
    >
      <div className="t-3xs ink3">{label}</div>
      <div className="mt-1 t-ui font-semibold text-fg">{value}</div>
    </div>
  );
}

function RecordBreakdown({
  title,
  entries,
  emptyLabel,
  testId,
}: {
  readonly title: string;
  readonly entries: Record<string, number>;
  readonly emptyLabel: string;
  readonly testId: string;
}) {
  const sorted = Object.entries(entries).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  return (
    <div
      data-testid={testId}
      className="space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s2_5u)]"
    >
      <div className="t-2xs font-medium text-fg">{title}</div>
      {sorted.length === 0 ? (
        <p className="m-0 t-2xs ink3">{emptyLabel}</p>
      ) : (
        <ul className="m-0 list-none space-y-1 p-0">
          {sorted.map(([key, count]) => (
            <li key={key} className="flex items-center justify-between gap-2 t-2xs">
              <span className="truncate font-mono text-fg">{key}</span>
              <span className="shrink-0 font-mono ink3">{count}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function SummaryContent({
  data,
  noDataLabel,
}: {
  readonly data: DecisionMetricsSummary;
  readonly noDataLabel: string;
}) {
  const { t } = useI18n();
  if (data.cardCount === 0) {
    return (
      <p data-testid="decision-metrics-empty" className="m-0 py-4 t-2xs ink3">
        {t("decision.metrics.empty")}
      </p>
    );
  }
  return (
    <div className="space-y-[var(--s3u)]" data-testid="decision-metrics-content">
      <div className="grid grid-cols-2 gap-[var(--s2u)] sm:grid-cols-3">
        <StatTile
          label={t("decision.metrics.cards")}
          value={String(data.cardCount)}
          testId="decision-metrics-card-count"
        />
        <StatTile
          label={t("decision.metrics.grounded")}
          value={`${data.claimsGrounded} / ${data.claimsTotal}`}
          testId="decision-metrics-grounded"
        />
        <StatTile
          label={t("decision.metrics.unverified")}
          value={String(data.unverifiedCount)}
          testId="decision-metrics-unverified"
        />
        <StatTile
          label={t("decision.metrics.unverifiedPerCard")}
          value={formatDecimal(data.unverifiedPerCard, noDataLabel)}
          testId="decision-metrics-unverified-per-card"
        />
        <StatTile
          label={t("decision.metrics.recommendedMatch")}
          value={formatRatio(data.recommendedMatchRate, noDataLabel)}
          testId="decision-metrics-recommended-match"
        />
        <StatTile
          label={t("decision.metrics.commandOutput")}
          value={formatRatio(data.commandOutputRatio, noDataLabel)}
          testId="decision-metrics-command-output"
        />
        <StatTile
          label={t("decision.metrics.dropped")}
          value={String(data.evidenceDropped)}
          testId="decision-metrics-dropped"
        />
      </div>
      <div className="grid gap-[var(--s2u)] sm:grid-cols-2">
        <RecordBreakdown
          title={t("decision.metrics.kinds")}
          entries={data.kinds}
          emptyLabel={noDataLabel}
          testId="decision-metrics-kinds"
        />
        <RecordBreakdown
          title={t("decision.metrics.codes")}
          entries={data.codes}
          emptyLabel={noDataLabel}
          testId="decision-metrics-codes"
        />
      </div>
    </div>
  );
}

export function DecisionMetricsSummaryPanel({
  initialSurface = "all",
  enabled = true,
  onDisabled,
}: {
  readonly initialSurface?: SurfaceFilter;
  readonly enabled?: boolean;
  readonly onDisabled?: () => void;
}) {
  const { t } = useI18n();
  const client = useClient();
  const [surface, setSurface] = useState<SurfaceFilter>(initialSurface);
  const [range, setRange] = useState<RangeFilter>("all");
  const [disabledByServer, setDisabledByServer] = useState(false);
  const [anchorNowMs, setAnchorNowMs] = useState(() => Date.now());

  const query = useMemo<DecisionMetricsQuery>(() => {
    const out: DecisionMetricsQuery = {};
    if (surface !== "all") out.surface = surface;
    if (range !== "all") {
      out.since = Math.max(0, Math.floor(anchorNowMs - RANGE_MS[range]));
    }
    return out;
  }, [surface, range, anchorNowMs]);

  const metricsQuery = useQuery({
    queryKey: decisionMetricsKeys.summary(query),
    queryFn: async ({ signal }) => {
      try {
        return await client.decisionMetrics.getSummary(query, signal);
      } catch (error) {
        if (isMetricsDisabledError(error)) {
          setDisabledByServer(true);
          onDisabled?.();
        }
        throw error;
      }
    },
    enabled: enabled && !disabledByServer,
    retry: false,
  });

  const noDataLabel = t("decision.metrics.noData");
  const isDisabled = disabledByServer || isMetricsDisabledError(metricsQuery.error);

  return (
    <div className="space-y-[var(--s3u)]" data-testid="decision-metrics-panel">
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
        <fieldset
          className="m-0 flex flex-wrap items-center gap-1 border-0 p-0"
          aria-label={t("decision.metrics.title")}
        >
          {SURFACES.map((option) => (
            <Button
              key={option}
              type="button"
              size="xs"
              variant={surface === option ? "secondary" : "ghost"}
              disabled={isDisabled}
              onClick={() => setSurface(option)}
              data-testid={`decision-metrics-surface-${option}`}
            >
              {t(`decision.metrics.surface.${option}`)}
            </Button>
          ))}
        </fieldset>
        <div className="flex flex-wrap items-center gap-1">
          {RANGES.map((option) => (
            <Button
              key={option}
              type="button"
              size="xs"
              variant={range === option ? "secondary" : "ghost"}
              disabled={isDisabled}
              onClick={() => {
                setAnchorNowMs(Date.now());
                setRange(option);
              }}
              data-testid={`decision-metrics-range-${option}`}
            >
              {t(`decision.metrics.range.${option}`)}
            </Button>
          ))}
        </div>
      </div>

      {isDisabled ? (
        <p role="status" data-testid="decision-metrics-disabled" className="m-0 py-4 t-2xs ink3">
          {t("decision.metrics.disabled")}
        </p>
      ) : metricsQuery.isLoading ? (
        <Skeleton className="h-40 rounded-[var(--r-md)]" />
      ) : metricsQuery.isError ? (
        <div className="flex flex-wrap items-center gap-[var(--s2u)]" role="alert">
          <p className="m-0 t-2xs text-[var(--failed)]" data-testid="decision-metrics-error">
            {t("decision.metrics.failed")}
          </p>
          <Button
            type="button"
            size="xs"
            variant="outline"
            onClick={() => void metricsQuery.refetch()}
          >
            {t("decision.metrics.retry")}
          </Button>
        </div>
      ) : metricsQuery.data ? (
        <SummaryContent data={metricsQuery.data} noDataLabel={noDataLabel} />
      ) : null}
    </div>
  );
}

export function DecisionMetricsDialog({
  open,
  onOpenChange,
  initialSurface = "all",
  onDisabled,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly initialSurface?: SurfaceFilter;
  readonly onDisabled?: () => void;
}) {
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-[600px]" data-testid="decision-metrics-dialog">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <BarChart3 className="size-4" aria-hidden="true" />
            {t("decision.metrics.title")}
          </DialogTitle>
        </DialogHeader>
        {open && (
          <DecisionMetricsSummaryPanel
            initialSurface={initialSurface}
            enabled={open}
            onDisabled={onDisabled}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}

interface DecisionMetricsContextValue {
  readonly openMetrics: (surface?: SurfaceFilter) => void;
  readonly disabled: boolean;
}

const DecisionMetricsContext = createContext<DecisionMetricsContextValue | null>(null);

export function useDecisionMetricsContext(): DecisionMetricsContextValue | null {
  return useContext(DecisionMetricsContext);
}

export function DecisionMetricsProvider({ children }: { readonly children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [surface, setSurface] = useState<SurfaceFilter>("all");
  const [disabled, setDisabled] = useState(false);

  const openMetrics = useCallback(
    (nextSurface: SurfaceFilter = "all") => {
      if (disabled) return;
      setSurface(nextSurface);
      setOpen(true);
    },
    [disabled],
  );

  const handleDisabled = useCallback(() => {
    setDisabled(true);
  }, []);

  const value = useMemo<DecisionMetricsContextValue>(
    () => ({ openMetrics, disabled }),
    [openMetrics, disabled],
  );

  return (
    <DecisionMetricsContext.Provider value={value}>
      {children}
      <DecisionMetricsDialog
        open={open}
        onOpenChange={setOpen}
        initialSurface={surface}
        onDisabled={handleDisabled}
      />
    </DecisionMetricsContext.Provider>
  );
}
