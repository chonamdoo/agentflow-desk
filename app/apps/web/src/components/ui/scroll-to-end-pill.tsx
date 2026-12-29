import { ArrowDown } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export function ScrollToEndPill({
  visible,
  onSelect,
  testId,
  hasNewResponse = false,
  className,
}: {
  visible: boolean;
  onSelect: () => void;
  testId: string;
  hasNewResponse?: boolean;
  className?: string;
}) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const label = hasNewResponse
    ? isKo
      ? `새 응답 · ${t("transcript.latest")}`
      : `New reply · ${t("transcript.latest")}`
    : t("transcript.latest");
  return (
    <div
      className={cn(
        "pointer-events-none absolute inset-x-0 z-10 flex justify-center transition-[opacity,visibility] duration-[var(--dur-2)] motion-reduce:transition-none",
        visible ? "visible opacity-100" : "invisible opacity-0",
        className,
      )}
    >
      <button
        type="button"
        data-testid={testId}
        data-has-new={hasNewResponse ? "true" : undefined}
        disabled={!visible}
        tabIndex={visible ? 0 : -1}
        onClick={onSelect}
        className={cn(
          "nara-focus-inset relative inline-flex h-9 items-center gap-1.5 rounded-[var(--r-pill)] border border-[var(--line)] bg-[var(--s1)] px-[var(--s3u)] text-[length:var(--t-ui)] font-medium whitespace-nowrap text-[var(--fg)] shadow-[var(--lift-2)] hover:bg-[var(--s2)] sm:h-8 dark:bg-[var(--s2)] dark:hover:bg-[var(--s3)] touch:after:absolute touch:after:inset-x-0 touch:after:-inset-y-1.5 touch:after:content-['']",
          visible && "pointer-events-auto",
        )}
      >
        <ArrowDown className="size-4 text-[var(--fg3)]" aria-hidden="true" />
        {label}
      </button>
    </div>
  );
}
