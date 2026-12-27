import type { UsageReport } from "@codeden/contracts";
import { Workflow } from "lucide-react";
import { money, percent } from "./format";

export function AutomationSpend({ report }: { report: UsageReport }) {
  const { manualCostUsd, automationCostUsd, factoryCostUsd, byAutomation } = report.automations;
  const total = manualCostUsd + automationCostUsd + factoryCostUsd;
  const parts = [
    { label: "Interactive", value: manualCostUsd, color: "var(--running)" },
    { label: "Automations", value: automationCostUsd, color: "var(--sealed)" },
    { label: "Factory", value: factoryCostUsd, color: "var(--done)" },
  ];
  return (
    <div className="card p-5">
      <div className="flex items-center gap-2">
        <Workflow className="size-4 text-fg4" />
        <h3 className="text-2xs font-semibold text-fg">Automation and factory spend</h3>
      </div>
      <div className="mt-3.5 flex h-2.5 overflow-hidden rounded-full bg-sunk shadow-[inset_0_0_0_1px_var(--line)]">
        {total > 0 &&
          parts.map((p) =>
            p.value > 0 ? (
              <div
                key={p.label}
                className="h-full"
                style={{ width: `${(p.value / total) * 100}%`, background: p.color }}
                title={`${p.label}: ${money(p.value)}`}
              />
            ) : null,
          )}
      </div>
      <div className="mt-3.5 space-y-2">
        {parts.map((p) => (
          <div key={p.label} className="flex items-center gap-2 text-2xs">
            <span
              className="size-2.5 shrink-0 rounded-[var(--r-xs)]"
              style={{ background: p.color }}
            />
            <span className="flex-1 text-fg2">{p.label}</span>
            <span className="font-mono text-fg tabular-nums">{money(p.value)}</span>
            <span className="w-9 text-right font-mono text-fg4 tabular-nums">
              {percent(total > 0 ? p.value / total : null)}
            </span>
          </div>
        ))}
      </div>
      {byAutomation.length > 0 ? (
        <ul className="mt-4 space-y-1.5 border-t border-line pt-3 text-2xs">
          {byAutomation.slice(0, 6).map((a) => (
            <li key={a.automationId} className="flex items-center gap-2 py-0.5">
              <span className="truncate text-fg">{a.name}</span>
              <span className="text-fg4">
                {a.sessions} {a.sessions === 1 ? "run" : "runs"}
              </span>
              <span className="ml-auto font-mono text-fg tabular-nums">{money(a.costUsd)}</span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="mt-4 border-t border-line pt-3 text-2xs text-fg3">
          No automation runs in this range.
        </p>
      )}
    </div>
  );
}
