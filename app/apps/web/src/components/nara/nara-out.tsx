import { FileText } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraOutBadge = "draft" | "sent" | "verified" | "unverified" | "stale";

export interface NaraOutItem {
  id: string;
  name: string;
  creator: string;
  sizeLabel?: string;
  versionLabel?: string;
  badge?: NaraOutBadge;
  thumbnail?: ReactNode;
  receivedCount?: number;
  totalCount?: number;
  onOpen?: () => void;
}

const BADGE_LABELS: Record<NaraOutBadge, string> = {
  draft: "초안",
  sent: "보냄",
  verified: "사람이 확인함",
  unverified: "확인 안 됨",
  stale: "구판 기준",
};

export function NaraOut({
  items,
  loading = false,
  className,
}: {
  items: readonly NaraOutItem[];
  loading?: boolean;
  className?: string;
}) {
  if (!loading && items.length === 0) return null;

  if (loading) {
    return (
      <div data-part="out" data-state="loading" className={cn("flex flex-wrap gap-3", className)}>
        <span className="h-32 w-44 rounded-[var(--r-lg)] bg-[var(--s2)]" />
      </div>
    );
  }

  return (
    <div data-part="out" className={cn("flex flex-wrap gap-3 md:pl-8", className)}>
      {items.map((item) => (
        <button
          key={item.id}
          type="button"
          onClick={item.onOpen}
          disabled={!item.onOpen}
          className="nara-focus-inset w-[176px] max-md:w-[calc(50%-6px)] min-w-0 rounded-[var(--r-lg)] border-0 bg-[var(--card)] p-1.5 pb-3 text-left shadow-none hover:bg-[var(--s2)] disabled:cursor-default"
        >
          <div className="mb-2 grid h-20 place-items-center overflow-hidden rounded-[var(--r-md)] bg-[var(--s2)] text-[var(--fg3)]">
            {item.thumbnail ?? <FileText className="size-6" aria-hidden="true" />}
          </div>
          <b className="block truncate px-2 text-[length:var(--t-body)] font-medium text-[var(--fg)]">
            {item.name}
          </b>
          <small className="block truncate px-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {item.creator}
            {item.sizeLabel ? ` · ${item.sizeLabel}` : ""}
            {item.versionLabel ? ` · ${item.versionLabel}` : ""}
            {typeof item.receivedCount === "number" && typeof item.totalCount === "number"
              ? ` · ${item.receivedCount}/${item.totalCount}`
              : ""}
          </small>
          {item.badge && (
            <span
              data-out-badge={item.badge}
              className={cn(
                "mx-2 mt-1 inline-block rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)]",
                item.badge === "stale" ? "text-[var(--failed)]" : "text-[var(--fg3)]",
              )}
            >
              {BADGE_LABELS[item.badge]}
            </span>
          )}
        </button>
      ))}
    </div>
  );
}
