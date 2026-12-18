import { AlertCircle, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

interface ListQueryState {
  readonly isError: boolean;
  readonly isPending: boolean;
  readonly errorUpdateCount: number;
}

export function listQueryFailed(query: ListQueryState): boolean {
  return query.isError || (query.isPending && query.errorUpdateCount > 0);
}

export function QueryErrorAlert({
  title,
  hint,
  retryLabel,
  retrying,
  onRetry,
  testId,
  className,
}: {
  readonly title: string;
  readonly hint: string;
  readonly retryLabel: string;
  readonly retrying: boolean;
  readonly onRetry: () => void;
  readonly testId: string;
  readonly className?: string;
}) {
  const { t } = useI18n();
  return (
    <div
      role="alert"
      data-testid={testId}
      className={cn(
        "flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-[var(--s4u)] py-[var(--s3_5u)] text-[length:var(--t-body)]",
        className,
      )}
    >
      <div className="flex min-w-0 flex-1 items-start gap-[var(--s2_5u)]">
        <AlertCircle className="mt-[var(--s0_5u)] size-4 shrink-0 text-destructive" />
        <div className="min-w-0">
          <p className="font-medium text-foreground">{title}</p>
          <p className="mt-[var(--s0_5u)] text-[length:var(--t-2xs)] text-muted-foreground">
            {hint}
          </p>
        </div>
      </div>
      <Button
        type="button"
        aria-label={retryLabel}
        size="sm"
        variant="outline"
        data-testid={`${testId}-retry`}
        className="pointer-coarse:min-h-11"
        disabled={retrying}
        onClick={onRetry}
      >
        <RefreshCw className={cn("size-3.5", retrying && "animate-spin")} />
        {t("inbox.tryAgain")}
      </Button>
    </div>
  );
}
