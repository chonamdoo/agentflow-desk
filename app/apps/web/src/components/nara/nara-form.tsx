import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export interface NaraFormField {
  id: string;
  label: string;
  control: ReactNode;
  error?: string;
}

export function NaraForm({
  fields,
  automationSummary,
  saveLabel = "저장",
  saving = false,
  saved = false,
  offline = false,
  onSave,
  className,
}: {
  fields: readonly NaraFormField[];
  automationSummary?: string;
  saveLabel?: string;
  saving?: boolean;
  saved?: boolean;
  offline?: boolean;
  onSave?: () => void;
  className?: string;
}) {
  return (
    <form
      data-part="form"
      data-offline={offline ? "true" : undefined}
      onSubmit={(event) => {
        event.preventDefault();
        if (!offline && !saving) onSave?.();
      }}
      className={cn(
        "rounded-[var(--r-lg)] bg-[var(--card)] px-4 py-2 shadow-[var(--lift-1)]",
        className,
      )}
    >
      <div className="divide-y divide-[var(--line)]">
        {fields.map((field) => (
          <div key={field.id} className="py-2">
            <div className="flex min-h-11 items-center justify-between gap-4">
              <span className="text-[length:var(--t-body)] text-[var(--fg3)]">{field.label}</span>
              <div className="flex shrink-0 items-center">{field.control}</div>
            </div>
            {field.error && (
              <p className="mt-1 text-[length:var(--t-2xs)] text-[var(--failed)]">{field.error}</p>
            )}
          </div>
        ))}
      </div>
      {automationSummary && (
        <p
          data-testid="nara-form-automation-summary"
          className="mt-2 rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 text-[length:var(--t-ui)] text-[var(--fg2)]"
        >
          {automationSummary}
        </p>
      )}
      {onSave && (
        <div className="flex items-center justify-end gap-2 pt-3 pb-2">
          {saved && <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">저장됨</span>}
          <button
            type="submit"
            disabled={offline || saving}
            data-testid="nara-form-save"
            className="nara-focus-inset inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-body)] font-semibold text-[var(--action-ink)] disabled:opacity-40"
          >
            {saving ? "저장 중..." : saveLabel}
          </button>
        </div>
      )}
    </form>
  );
}
