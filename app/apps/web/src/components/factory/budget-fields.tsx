import type { FactoryLimits } from "@codeden/contracts";
import { useId } from "react";
import { Field } from "@/components/automations/form-bits";
import { NumberField } from "@/components/common/number-field";

type Budget = FactoryLimits["dailyBudget"];

function BudgetField({
  label,
  budget,
  onChange,
  help,
  placeholder,
}: {
  label: string;
  budget: Budget;
  onChange: (b: Budget) => void;
  help: string;
  placeholder: string;
}) {
  const id = useId();
  return (
    <Field label={label} htmlFor={id} help={help}>
      <NumberField
        id={id}
        decimal
        optional
        min={0}
        value={budget.usd}
        placeholder={placeholder}
        onChange={(usd) => onChange(usd ? { usd } : {})}
        className="text-[length:var(--t-ui)]"
      />
    </Field>
  );
}

export function BudgetFields({
  limits,
  onChange,
}: {
  limits: FactoryLimits;
  onChange: (l: FactoryLimits) => void;
}) {
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <BudgetField
        label="Daily budget (USD)"
        budget={limits.dailyBudget}
        onChange={(dailyBudget) => onChange({ ...limits, dailyBudget })}
        help="The loop pauses until tomorrow when today's spend reaches it."
        placeholder="e.g. 10"
      />
      <BudgetField
        label="Per-item cap (USD)"
        budget={limits.itemBudget}
        onChange={(itemBudget) => onChange({ ...limits, itemBudget })}
        help="Optional. An item that spends this much stops and waits for you; a retry gives it the same again. Empty: no cap."
        placeholder="No cap"
      />
    </div>
  );
}
