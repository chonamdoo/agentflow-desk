import type { DiffFile } from "@codeden/contracts";
import { ChevronDown, Eye } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";

export function CollapsedFile({
  file,
  actions,
  onOpen,
}: {
  file: DiffFile;
  actions: ReactNode;
  onOpen: () => void;
}) {
  const { t } = useI18n();
  return (
    <div
      className="flex flex-wrap items-center gap-2 bg-[var(--s1,var(--card))] px-3 py-2.5"
      data-testid="diff-collapsed-file"
    >
      <span className="min-w-0 flex-1 truncate font-mono text-xs font-medium text-[var(--fg,var(--foreground))]">
        {file.path}
      </span>
      <span className="inline-flex shrink-0 items-center gap-1 text-3xs tabular-nums">
        <span className="rounded-full bg-[color-mix(in_oklch,var(--done,var(--status-done))_12%,transparent)] px-1.5 py-px font-mono text-diff-add">
          +{file.additions}
        </span>
        <span className="rounded-full bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_12%,transparent)] px-1.5 py-px font-mono text-diff-del">
          −{file.deletions}
        </span>
      </span>
      <span className="text-3xs text-[var(--fg3,var(--muted-foreground))]">
        {t("diff.largeHidden")}
      </span>
      {actions}
      <Button size="xs" variant="secondary" className="gap-1" onClick={onOpen}>
        <Eye className="size-3" /> {t("diff.showDiff")}
      </Button>
    </div>
  );
}

export function MoreFiles({
  drawn,
  total,
  onMore,
}: {
  drawn: number;
  total: number;
  onMore: () => void;
}) {
  const { t } = useI18n();
  return (
    <div
      className="flex items-center justify-between gap-3 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5 text-xs shadow-[var(--lift-1)]"
      data-testid="diff-more-files"
    >
      <span className="text-[var(--fg3,var(--muted-foreground))] tabular-nums">
        {t("diff.showingFiles", { shown: drawn, total })}
      </span>
      <Button size="xs" variant="secondary" className="gap-1" onClick={onMore}>
        <ChevronDown className="size-3" /> {t("diff.showMoreFiles")}
      </Button>
    </div>
  );
}
