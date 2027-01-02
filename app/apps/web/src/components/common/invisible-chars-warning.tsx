import { AlertTriangle } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export function InvisibleCharsWarning({
  count,
  compact = false,
  testId,
  className,
}: {
  readonly count: number;
  readonly compact?: boolean;
  readonly testId?: string;
  readonly className?: string;
}) {
  const { lang } = useI18n();
  if (count <= 0) return null;
  const message =
    lang === "ko"
      ? compact
        ? `숨은 방향·제어 문자 ${count}개를 <U+XXXX>로 표시했어요.`
        : `숨은 방향·제어 문자 ${count}개를 <U+XXXX>로 표시했어요. 실행되는 원문과 보이는 순서를 꼭 확인하세요.`
      : compact
        ? `${count} hidden bidi or control characters are shown as <U+XXXX>.`
        : `${count} hidden bidi or control characters are shown as <U+XXXX>. Check the exact text and order before continuing.`;
  return (
    <div
      role="alert"
      data-testid={testId}
      data-invisible-count={count}
      className={cn(
        "flex items-start gap-[var(--s2u)] rounded-lg bg-[color-mix(in_oklch,var(--failed)_12%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg,var(--foreground))]",
        compact && "px-[var(--s2u)] py-[var(--s1u)]",
        className,
      )}
    >
      <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--failed)]" />
      <span className="min-w-0 break-words">{message}</span>
    </div>
  );
}
