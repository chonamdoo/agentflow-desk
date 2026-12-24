import { useI18n } from "@/lib/i18n";
import { DEFAULT_REVIEW_MIN_APPROVALS } from "./af-workflow-codec";

const APPROVAL_CHOICES = [2, 3];

export function AfMinApprovalsField({
  value,
  disabled,
  onChange,
}: {
  value: number | null;
  disabled: boolean;
  onChange: (next: number) => void;
}) {
  const { t } = useI18n();
  const current = value ?? DEFAULT_REVIEW_MIN_APPROVALS;
  const choices = APPROVAL_CHOICES.includes(current)
    ? APPROVAL_CHOICES
    : [...APPROVAL_CHOICES, current].sort((a, b) => a - b);

  return (
    <div className="space-y-1">
      <label htmlFor="af-inspector-min-approvals" className="t-2xs font-medium text-[var(--fg3)]">
        {t("settings.workflow.minApprovals")}
      </label>
      <select
        id="af-inspector-min-approvals"
        data-testid="af-inspector-min-approvals"
        aria-describedby="af-inspector-min-approvals-help"
        disabled={disabled}
        value={current}
        onChange={(e) => onChange(Number(e.target.value))}
        className="in h-8 w-full px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)] disabled:opacity-60"
      >
        {choices.map((count) => (
          <option key={count} value={count}>
            {t("settings.workflow.minApprovalsCount", { count })}
          </option>
        ))}
      </select>
      <p id="af-inspector-min-approvals-help" className="t-2xs font-normal text-[var(--fg4)]">
        {t("settings.workflow.minApprovalsHelp")}
      </p>
      {current > DEFAULT_REVIEW_MIN_APPROVALS && (
        <p
          role="status"
          data-testid="af-inspector-min-approvals-note"
          className="t-2xs font-normal text-[var(--needs)]"
        >
          {t("settings.workflow.minApprovalsMany", { count: current })}
        </p>
      )}
    </div>
  );
}
