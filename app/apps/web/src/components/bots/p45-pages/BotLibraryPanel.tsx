import { useMemo, useState } from "react";
import {
  type BotLibraryEntry,
  type LibraryCategory,
  type LibraryIntegrityStatus,
  MAX_RENDERED_LIBRARY_ROWS,
} from "../../../../../../packages/contracts/src/p45-pages";

export interface BotLibraryPanelProps {
  entries: readonly BotLibraryEntry[];
  onSelectEntry?: (entry: BotLibraryEntry) => void;
}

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
    <section data-testid="bot-library-panel">
      <header>
        <h2>Bot Library</h2>
        <div role="tablist" aria-label="Library categories">
          {(["all", "pages", "files", "apps"] as const).map((tab) => (
            <button
              key={tab}
              type="button"
              role="tab"
              aria-selected={category === tab}
              onClick={() => setCategory(tab)}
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
        />
      </header>

      <ul data-testid="bot-library-list">
        {visibleEntries.map((entry) => (
          <li key={`${entry.category}:${entry.id}`} data-testid={`library-row-${entry.id}`}>
            <button type="button" onClick={() => onSelectEntry?.(entry)}>
              <span>{entry.title}</span>
              <span data-integrity={entry.integrity}>{entry.integrity}</span>
              <span>{entry.subtype}</span>
              {entry.tamperReason ? <span>{entry.tamperReason}</span> : null}
            </button>
          </li>
        ))}
      </ul>
      {totalFiltered > MAX_RENDERED_LIBRARY_ROWS ? (
        <p data-testid="library-row-cap-notice">Displaying top {MAX_RENDERED_LIBRARY_ROWS} rows</p>
      ) : null}
    </section>
  );
}
