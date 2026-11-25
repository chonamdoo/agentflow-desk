import {
  type BotLibraryEntry,
  type LibraryCategory,
  type LibraryIntegrityStatus,
  MAX_RENDERED_LIBRARY_ROWS,
} from "@codeden/contracts/bots";
import { useMemo, useState } from "react";
import {
  AF_INPUT_CLASS,
  AF_SURFACE_CARD,
  AF_SURFACE_LIST,
  type StatusGlyphKind,
  TONE_VARS,
  type ToneKey,
  tonePillStyle,
} from "../bot-design-tokens";

export interface BotLibraryPanelProps {
  entries: readonly BotLibraryEntry[];
  onSelectEntry?: (entry: BotLibraryEntry) => void;
}

const INTEGRITY_META: Record<LibraryIntegrityStatus, { tone: ToneKey; glyph: StatusGlyphKind }> = {
  SEALED: { tone: "sealed", glyph: "done" },
  DRAFT: { tone: "needs", glyph: "needs" },
  TAMPERED: { tone: "failed", glyph: "blocked" },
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
      className={`flex flex-col gap-3 p-4 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="mr-auto text-[15px] font-semibold tracking-tight text-foreground">
          Bot Library
        </h2>
        <div
          role="tablist"
          aria-label="Library categories"
          className="inline-flex items-center rounded-full border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-0.5"
        >
          {(["all", "pages", "files", "apps"] as const).map((tab) => {
            const active = category === tab;
            return (
              <button
                key={tab}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => setCategory(tab)}
                className={`rounded-full px-3 py-1 text-[11px] font-semibold transition-colors ${
                  active
                    ? "bg-[var(--s2,var(--secondary))] text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]"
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
            );
          })}
        </div>
        <select
          aria-label="Integrity filter"
          value={integrity}
          onChange={(e) => setIntegrity(e.target.value as "all" | LibraryIntegrityStatus)}
          className={`${AF_INPUT_CLASS} py-1`}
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
          className={`${AF_INPUT_CLASS} py-1`}
        />
      </header>

      <ul
        data-testid="bot-library-list"
        className={`${AF_SURFACE_LIST} divide-y divide-[var(--line,var(--border))]`}
      >
        {visibleEntries.map((entry) => {
          const meta = INTEGRITY_META[entry.integrity];
          return (
            <li key={`${entry.category}:${entry.id}`} data-testid={`library-row-${entry.id}`}>
              <button
                type="button"
                onClick={() => onSelectEntry?.(entry)}
                className="flex w-full flex-wrap items-center gap-2.5 px-3.5 py-2.5 text-left text-xs transition-colors hover:bg-[var(--s2,var(--secondary))]"
              >
                <span className="font-semibold text-foreground">{entry.title}</span>
                <span
                  data-integrity={entry.integrity}
                  style={tonePillStyle(meta.tone)}
                  className="rounded-full px-2 py-0.5 text-[10px] font-semibold"
                >
                  {entry.integrity}
                </span>
                <span className="font-mono text-[11px] text-muted-foreground">{entry.subtype}</span>
                {entry.tamperReason ? (
                  <span
                    className="ml-auto font-mono text-[11px] font-medium"
                    style={{ color: TONE_VARS.failed }}
                  >
                    {entry.tamperReason}
                  </span>
                ) : null}
              </button>
            </li>
          );
        })}
      </ul>
      {totalFiltered > MAX_RENDERED_LIBRARY_ROWS ? (
        <p
          data-testid="library-row-cap-notice"
          className="font-mono text-[11px] text-muted-foreground"
        >
          Displaying top {MAX_RENDERED_LIBRARY_ROWS} rows
        </p>
      ) : null}
    </section>
  );
}
