import type { FollowupSuggestion } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";

export interface FollowupControl {
  readonly suggestions: readonly FollowupSuggestion[];
  readonly sendOnClick: boolean;
  readonly busy: boolean;
  readonly onSend: (prompt: string) => void;
}

export function FollowupSuggestionRow({
  suggestion,
  index,
  total,
  sendOnClick,
  busy,
  onApply,
}: {
  readonly suggestion: FollowupSuggestion;
  readonly index: number;
  readonly total: number;
  readonly sendOnClick: boolean;
  readonly busy: boolean;
  readonly onApply: () => void;
}) {
  const { t } = useI18n();
  const { prompt } = suggestion;
  return (
    <div data-testid="composer-followup-suggestion" className="message-suggestion min-w-0">
      <span role="status" className="sr-only">
        {t("composer.followup.status", { current: index + 1, total, prompt })}
      </span>
      <button
        type="button"
        data-testid="composer-followup-apply"
        aria-label={t(sendOnClick ? "composer.followup.sendAria" : "composer.followup.insertAria", {
          prompt,
        })}
        disabled={sendOnClick && busy}
        onClick={onApply}
        className="nara-focus-inset block max-h-[min(260px,45dvh)] min-h-11 w-full overflow-y-auto rounded-[var(--r-md)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-left wrap-anywhere whitespace-pre-wrap text-[var(--fg3)] transition-colors scroll-thin enabled:hover:bg-[var(--s3)] enabled:hover:text-[var(--fg)] disabled:cursor-not-allowed"
      >
        {prompt}
      </button>
    </div>
  );
}
