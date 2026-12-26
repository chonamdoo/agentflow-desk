import type { BudgetStatus, UsageBudget, UsageSettings } from "@codeden/contracts";
import { BellRing, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { NumberField } from "@/components/common/number-field";
import { NaraNum } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { Meter } from "@/components/ui/design-system";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useBudgets, useSaveUsageSettings, useUsageSettings } from "./api";
import { money } from "./format";

const BUDGET_METER_TONE: Record<BudgetStatus["state"], "done" | "needs" | "failed"> = {
  ok: "done",
  warning: "needs",
  exceeded: "failed",
};
const STATE_TEXT: Record<BudgetStatus["state"], string> = {
  ok: "On track",
  warning: "Near the limit",
  exceeded: "Over the limit",
};

function BudgetRow({
  status,
  scope,
  onDelete,
}: {
  status: BudgetStatus;
  scope: string;
  onDelete: () => void;
}) {
  const { budget, spentUsd, percent, state } = status;
  return (
    <div className="space-y-2 py-3.5" data-testid="budget-row" data-budget-state={state}>
      <div className="flex items-start gap-2 text-xs">
        <NaraNum
          label={`${scope} · ${budget.period === "daily" ? "per day" : "per month"} · alert at ${budget.warnAtPercent}%`}
          value={`${money(spentUsd)} / ${money(budget.limitUsd)}`}
          compareLabel={`${Math.round(percent)}%`}
          className="min-w-0 flex-1"
        />
        <span
          className={cn(
            "shrink-0 pt-0.5 text-[length:var(--t-2xs)]",
            state === "exceeded"
              ? "font-semibold text-[var(--failed)]"
              : state === "warning"
                ? "font-semibold text-[var(--needs)]"
                : "font-normal text-[var(--fg3)]",
          )}
        >
          {STATE_TEXT[state]}
        </span>
        <Button
          variant="ghost"
          size="icon-xs"
          className="nara-focus-inset"
          aria-label={`Delete ${scope} budget`}
          onClick={onDelete}
        >
          <Trash2 />
        </Button>
      </div>
      <Meter
        value={Math.min(100, Math.round(percent))}
        max={100}
        tone={BUDGET_METER_TONE[state]}
        aria-label={`${scope} budget progress`}
      />
    </div>
  );
}

function scrollToBudgets(panel: HTMLDivElement | null) {
  if (panel?.ownerDocument.location.hash === "#usage-budgets")
    panel.scrollIntoView({ block: "center" });
}

/** Daily and monthly spend alerts, globally or per project, raised as inbox items. */
export function BudgetsPanel() {
  const { t } = useI18n();
  const budgets = useBudgets();
  const settings = useUsageSettings();
  const save = useSaveUsageSettings();
  // Undefined until the snapshot loads: a budget's project isn't "deleted" before then (#400).
  const projects = useSnapshot().data?.projects;
  const [adding, setAdding] = useState(false);
  const [projectId, setProjectId] = useState("all");
  const [period, setPeriod] = useState<UsageBudget["period"]>("daily");
  const [limit, setLimit] = useState(25);
  const [warnAtPercent, setWarn] = useState(80);

  const current: UsageSettings | undefined = settings.data?.settings;
  const projectName = (id: string | null) =>
    !id
      ? "All projects"
      : !projects
        ? "…"
        : (projects.find((p) => p.id === id)?.name ?? "Deleted project");

  const persist = (next: UsageSettings, message: string) =>
    save.mutate(next, {
      onSuccess: () => toast.success(message),
      onError: (e) => toast.error(e.message),
    });

  const add = () => {
    if (!current) return;
    if (!(limit > 0)) {
      toast.error("Enter a limit above $0");
      return;
    }
    const budget: UsageBudget = {
      id: `budget-${Date.now().toString(36)}`,
      projectId: projectId === "all" ? null : projectId,
      period,
      limitUsd: limit,
      warnAtPercent,
      enabled: true,
    };
    persist({ ...current, budgets: [...current.budgets, budget] }, "Budget added");
    setAdding(false);
  };

  const list = budgets.data?.budgets ?? [];
  return (
    <div
      className="rounded-[var(--r-lg)] bg-[var(--card)] p-5 shadow-[var(--lift-1)]"
      id="usage-budgets"
      ref={scrollToBudgets}
      data-testid="budgets-panel"
    >
      <div className="flex items-center gap-2">
        <BellRing className="size-4 text-fg4" />
        <h3 className="text-2xs font-semibold text-fg">Budgets and alerts</h3>
        {!adding && (
          <Button
            variant="outline"
            size="xs"
            className="ml-auto"
            onClick={() => setAdding(true)}
            disabled={!current}
          >
            <Plus /> Add budget
          </Button>
        )}
      </div>
      {budgets.data && list.length === 0 && !adding && (
        <p className="py-4 text-xs text-fg3">No budgets yet.</p>
      )}
      <div className="divide-y divide-line">
        {list.map((s) => (
          <BudgetRow
            key={s.budget.id}
            status={s}
            scope={projectName(s.budget.projectId)}
            onDelete={() =>
              current &&
              persist(
                { ...current, budgets: current.budgets.filter((b) => b.id !== s.budget.id) },
                "Budget removed",
              )
            }
          />
        ))}
      </div>
      {adding && (
        <div className="mt-3 grid grid-cols-2 gap-2 border-t border-line pt-3 text-xs md:grid-cols-[1.4fr_1fr_1fr_1fr_auto]">
          <Select value={projectId} onValueChange={setProjectId}>
            <SelectTrigger size="sm" aria-label="Scope" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All projects</SelectItem>
              {projects?.map((p) => (
                <SelectItem key={p.id} value={p.id}>
                  {p.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Select value={period} onValueChange={(v) => setPeriod(v as UsageBudget["period"])}>
            <SelectTrigger size="sm" aria-label="Period" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="daily">Per day</SelectItem>
              <SelectItem value="monthly">Per month</SelectItem>
            </SelectContent>
          </Select>
          <NumberField
            aria-label="Limit in USD"
            decimal
            min={0}
            className="h-7"
            value={limit}
            onChange={setLimit}
            placeholder="Limit $"
          />
          <NumberField
            aria-label="Alert at percent"
            min={1}
            max={100}
            className="h-7"
            value={warnAtPercent}
            onChange={setWarn}
            placeholder="Alert %"
          />
          <div className="col-span-2 flex justify-end gap-1 md:col-span-1">
            <Button size="sm" variant="ghost" onClick={() => setAdding(false)}>
              {t("ambient.cancel")}
            </Button>
            <Button size="sm" onClick={add} disabled={save.isPending}>
              {t("common.save")}
            </Button>
          </div>
        </div>
      )}
      <p className="mt-3 text-2xs text-fg3">
        Crossing the alert level or the limit puts an item in your inbox and sends a notification.
        Factory limits enforce the same figures.
      </p>
    </div>
  );
}
