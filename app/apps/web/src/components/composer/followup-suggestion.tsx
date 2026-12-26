import type { FollowupSuggestion } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";

export interface FollowupControl {
  readonly suggestions: readonly FollowupSuggestion[];
  readonly sendOnClick: boolean;
  readonly busy: boolean;
  readonly onSend: (prompt: string) => void;
}

export function FollowupSuggestionBar({
  suggestion,
  index,
  total,
  sendOnClick,
  busy,
  onCycle,
  onApply,
}: {
  readonly suggestion: FollowupSuggestion;
  readonly index: number;
  readonly total: number;
  readonly sendOnClick: boolean;
  readonly busy: boolean;
  readonly onCycle: () => void;
  readonly onApply: () => void;
}) {
  const { t } = useI18n();
  const actionLabel = t(sendOnClick ? "composer.followup.send" : "composer.followup.insert");
  const actionAria = t(
    sendOnClick ? "composer.followup.sendAria" : "composer.followup.insertAria",
    { label: suggestion.label ?? suggestion.prompt },
  );
  return (
    <div
      data-testid="composer-followup-suggestion"
      className="flex flex-wrap items-center justify-end gap-1.5 px-3 pb-1.5"
    >
      <span role="status" className="sr-only">
        {t("composer.followup.status", {
          current: index + 1,
          total,
          prompt: suggestion.prompt,
        })}
      </span>
      {total > 1 ? (
        <button
          type="button"
          data-testid="composer-followup-cycle"
          aria-label={t("composer.followup.cycleAria", { current: index + 1, total })}
          onClick={onCycle}
          className="nara-focus-inset inline-flex min-h-7 items-center rounded-[var(--r-pill)] bg-[var(--s2)] px-2.5 text-2xs font-medium text-[var(--fg3)] tabular-nums transition-colors hover:bg-[var(--s3)] hover:text-[var(--fg)] pointer-coarse:min-h-11 pointer-coarse:px-3"
        >
          {index + 1}/{total}
        </button>
      ) : null}
      <button
        type="button"
        data-testid="composer-followup-apply"
        title={suggestion.prompt}
        aria-label={actionAria}
        disabled={sendOnClick && busy}
        onClick={onApply}
        className="nara-focus-inset inline-flex min-h-7 items-center gap-1.5 rounded-[var(--r-pill)] bg-[var(--s2)] px-2.5 text-2xs font-medium text-[var(--fg2)] transition-colors hover:bg-[var(--s3)] hover:text-[var(--fg)] disabled:opacity-[var(--op-disabled)] pointer-coarse:min-h-11 pointer-coarse:px-3"
      >
        <span>{actionLabel}</span>
        {!sendOnClick ? (
          <kbd className="hidden rounded bg-[var(--s1)] px-1 font-mono text-3xs text-[var(--fg3)] sm:inline">
            Tab
          </kbd>
        ) : null}
      </button>
    </div>
  );
}
