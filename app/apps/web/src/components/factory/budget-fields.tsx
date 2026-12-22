import type { FactoryLimits } from "@codeden/contracts";
import { useId } from "react";
import { Field } from "@/components/automations/form-bits";
import { NumberField } from "@/components/common/number-field";

type Budget = FactoryLimits["dailyBudget"];

function withUsd({ usd: _usd, ...rest }: Budget, usd: number | null): Budget {
  return usd ? { ...rest, usd } : rest;
}

export function BudgetFields({
  limits,
  onChange,
}: {
  limits: FactoryLimits;
  onChange: (l: FactoryLimits) => void;
}) {
  const id = useId();
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <Field
        label="Daily budget (USD)"
        htmlFor={`${id}-daily`}
        help="The loop pauses until tomorrow when today's spend reaches it."
      >
        <NumberField
          id={`${id}-daily`}
          decimal
          optional
          min={0}
          value={limits.dailyBudget.usd}
          placeholder="e.g. 10"
          onChange={(usd) => onChange({ ...limits, dailyBudget: withUsd(limits.dailyBudget, usd) })}
          className="text-[length:var(--t-ui)]"
        />
      </Field>
      <Field
        label="Per-item cap (USD)"
        htmlFor={`${id}-item`}
        help="Optional. An item that spends this much stops and waits for you. Empty: no cap."
      >
        <NumberField
          id={`${id}-item`}
          decimal
          optional
          min={0}
          value={limits.itemBudget.usd}
          placeholder="No cap"
          onChange={(usd) => onChange({ ...limits, itemBudget: withUsd(limits.itemBudget, usd) })}
          className="text-[length:var(--t-ui)]"
        />
      </Field>
    </div>
  );
}
