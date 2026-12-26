import { Check, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { cn } from "@/lib/utils";

export interface NaraPickOption {
  id: string;
  label: string;
  meta?: string;
  storageInfo?: string;
}

export function NaraPick({
  options,
  selectedId,
  onSelect,
  placeholder = "찾기",
  emptyText = "찾는 것이 없어요.",
  errorText,
  onRetry,
  loading = false,
  className,
}: {
  options: readonly NaraPickOption[];
  selectedId?: string | null;
  onSelect: (id: string) => void;
  placeholder?: string;
  emptyText?: string;
  errorText?: string;
  onRetry?: () => void;
  loading?: boolean;
  className?: string;
}) {
  const [query, setQuery] = useState("");
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options;
    return options.filter(
      (option) =>
        option.label.toLowerCase().includes(q) || (option.meta?.toLowerCase().includes(q) ?? false),
    );
  }, [options, query]);

  return (
    <div data-part="pick" className={cn("space-y-2", className)}>
      <div className="flex items-center gap-2 rounded-[var(--r-md)] bg-[var(--sunk)] px-3 focus-within:outline-[length:var(--border-focus)] focus-within:outline-solid focus-within:outline-[var(--fg3)]">
        <Search className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <input
          type="text"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={placeholder}
          aria-label={placeholder}
          className="h-10 min-w-0 flex-1 border-0 bg-transparent text-[length:var(--t-body)] text-[var(--fg)] outline-none placeholder:text-[var(--fg4)]"
        />
      </div>
      {loading ? (
        <div className="grid gap-1.5" aria-busy="true">
          <span className="h-9 rounded-[var(--r-md)] bg-[var(--s2)]" />
          <span className="h-9 rounded-[var(--r-md)] bg-[var(--s2)]" />
          <span className="h-9 rounded-[var(--r-md)] bg-[var(--s2)]" />
        </div>
      ) : errorText ? (
        <div className="flex items-center justify-between gap-2 px-2 text-[length:var(--t-ui)] text-[var(--failed)]">
          <span>{errorText}</span>
          {onRetry && (
            <button
              type="button"
              onClick={onRetry}
              className="nara-focus-inset rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-1 text-[var(--fg)]"
            >
              다시 하기
            </button>
          )}
        </div>
      ) : filtered.length === 0 ? (
        <p className="px-2 text-[length:var(--t-ui)] text-[var(--fg3)]">{emptyText}</p>
      ) : (
        <div className="flex flex-col gap-0.5">
          {filtered.map((option) => {
            const active = option.id === selectedId;
            return (
              <button
                key={option.id}
                type="button"
                aria-current={active ? "true" : undefined}
                onClick={() => onSelect(option.id)}
                className="nara-row min-h-9 gap-2 px-2 py-1.5"
              >
                <span className="min-w-0 flex-1">
                  <b className="block truncate font-medium">{option.label}</b>
                  {(option.meta || option.storageInfo) && (
                    <small className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                      {[option.meta, option.storageInfo].filter(Boolean).join(" · ")}
                    </small>
                  )}
                </span>
                {active && (
                  <Check className="size-4 shrink-0 text-[var(--fg)]" aria-hidden="true" />
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
