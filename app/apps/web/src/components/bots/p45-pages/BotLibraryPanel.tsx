import {
  type BotLibraryEntry,
  type LibraryCategory,
  type LibraryIntegrityStatus,
  MAX_RENDERED_LIBRARY_ROWS,
} from "@codeden/contracts/bots";
import { useMemo, useState } from "react";

export interface BotLibraryPanelProps {
  entries: readonly BotLibraryEntry[];
  onSelectEntry?: (entry: BotLibraryEntry) => void;
}

const INTEGRITY_STYLES: Record<LibraryIntegrityStatus, string> = {
  SEALED: "border-indigo-500/35 bg-indigo-500/15 text-indigo-700 dark:text-indigo-300",
  DRAFT: "border-status-waiting/35 bg-status-waiting/15 text-status-waiting",
  TAMPERED: "border-destructive/40 bg-destructive/15 text-destructive",
};

export function BotLibraryPanel({ entries, onSelectEntry }: BotLibraryPanelProps) {
  const [category, setCategory] = useState<"all" | LibraryCategory>("all");
  const [integrity, setIntegrity] = useState<"all" | LibraryIntegrityStatus>("all");
  const [search, setSearch] = useState("");

  const { visibleEntries, totalFiltered } = useMemo(() => {
    const needle = search.trim().toLowerCase();
    const filtered = entries.filter((item) => {
      if (category !== "all" && item.category !== category) return false;
      if (integrity !== "all" && item.integrity !== integrity) return false;
      if (
        needle.length > 0 &&
        !item.title.toLowerCase().includes(needle) &&
        !item.id.toLowerCase().includes(needle)
      ) {
        return false;
      }
      return true;
    });
    return {
      visibleEntries: filtered.slice(0, MAX_RENDERED_LIBRARY_ROWS),
      totalFiltered: filtered.length,
    };
  }, [entries, category, integrity, search]);

  return (
    <section
      data-testid="bot-library-panel"
      className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4"
    >
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="mr-auto text-sm font-semibold text-foreground">Bot Library</h2>
        <div
          role="tablist"
          aria-label="Library categories"
          className="flex items-center gap-1 rounded-lg border border-border bg-surface p-0.5"
        >
          {(["all", "pages", "files", "apps"] as const).map((tab) => (
            <button
              key={tab}
              type="button"
              role="tab"
              aria-selected={category === tab}
              onClick={() => setCategory(tab)}
              className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                category === tab
                  ? "bg-primary text-primary-foreground"
                  : "text-muted-foreground hover:text-foreground"
              }`}
            >
              {tab === "all"
                ? "All"
                : tab === "pages"
                  ? "Pages"
                  : tab === "files"
                    ? "Files"
                    : "Apps"}
            </button>
          ))}
        </div>
        <select
          aria-label="Integrity filter"
          value={integrity}
          onChange={(e) => setIntegrity(e.target.value as "all" | LibraryIntegrityStatus)}
          className="rounded-md border border-input bg-surface px-2 py-1 text-xs text-foreground"
        >
          <option value="all">All Integrity</option>
          <option value="SEALED">SEALED</option>
          <option value="DRAFT">DRAFT</option>
          <option value="TAMPERED">TAMPERED</option>
        </select>
        <input
          aria-label="Search library"
          type="text"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="Search library..."
          className="rounded-md border border-input bg-surface px-2.5 py-1 text-xs text-foreground placeholder:text-muted-foreground"
        />
      </header>

      <ul data-testid="bot-library-list" className="flex flex-col gap-1.5">
        {visibleEntries.map((entry) => (
          <li key={`${entry.category}:${entry.id}`} data-testid={`library-row-${entry.id}`}>
            <button
              type="button"
              onClick={() => onSelectEntry?.(entry)}
              className="flex w-full flex-wrap items-center gap-2 rounded-lg border border-border bg-surface px-3 py-2 text-left text-xs transition-colors hover:border-primary/40 hover:bg-accent/50"
            >
              <span className="font-medium text-foreground">{entry.title}</span>
              <span
                data-integrity={entry.integrity}
                className={`rounded-full border px-2 py-0.5 text-[10px] font-semibold ${INTEGRITY_STYLES[entry.integrity]}`}
              >
                {entry.integrity}
              </span>
              <span className="font-mono text-[11px] text-muted-foreground">{entry.subtype}</span>
              {entry.tamperReason ? (
                <span className="ml-auto text-[11px] font-medium text-destructive">
                  {entry.tamperReason}
                </span>
              ) : null}
            </button>
          </li>
        ))}
      </ul>
      {totalFiltered > MAX_RENDERED_LIBRARY_ROWS ? (
        <p data-testid="library-row-cap-notice" className="text-xs text-muted-foreground">
          Displaying top {MAX_RENDERED_LIBRARY_ROWS} rows
        </p>
      ) : null}
    </section>
  );
}
