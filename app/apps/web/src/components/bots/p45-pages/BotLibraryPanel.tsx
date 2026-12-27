import {
  type BotLibraryEntry,
  type LibraryCategory,
  type LibraryIntegrityStatus,
  MAX_RENDERED_LIBRARY_ROWS,
} from "@codeden/contracts/bots";
import { useMemo, useState } from "react";
import {
  AF_INPUT_CLASS,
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
    <section data-testid="bot-library-panel" className="flex flex-col gap-[var(--s2_5u)]">
      <header className="flex flex-wrap items-center gap-[var(--s2u)] px-[var(--s2u)]">
        <h2 className="mr-auto text-[length:var(--t-body)] font-semibold text-fg">
          봇이 만든 자료
        </h2>
        <div
          role="tablist"
          aria-label="Library categories"
          className="inline-flex items-center rounded-[var(--r-pill)] border border-line bg-sunk p-[var(--s0_5u)]"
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
                className={`rounded-[var(--r-pill)] px-[var(--s3u)] py-[var(--s1u)] text-[length:var(--t-2xs)] font-semibold transition-colors focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] max-md:min-h-[var(--sz-control-lg)] ${
                  active
                    ? "bg-[var(--sel)] text-fg"
                    : "text-fg3 hover:bg-[var(--hov)] hover:text-fg"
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
          className={`${AF_INPUT_CLASS} py-[var(--s1u)] max-md:min-h-[var(--sz-control-lg)]`}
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
          placeholder="자료 찾기..."
          className={`${AF_INPUT_CLASS} py-[var(--s1u)] max-md:min-h-[var(--sz-control-lg)]`}
        />
      </header>

      <ul data-testid="bot-library-list" className="flex flex-col divide-y divide-line">
        {visibleEntries.map((entry) => {
          const meta = INTEGRITY_META[entry.integrity];
          return (
            <li key={`${entry.category}:${entry.id}`} data-testid={`library-row-${entry.id}`}>
              <button
                type="button"
                onClick={() => onSelectEntry?.(entry)}
                className="flex min-h-[var(--sz-control-lg)] w-full flex-wrap items-center gap-[var(--s2_5u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s2u)] text-left text-[length:var(--t-2xs)] transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
              >
                <span className="font-medium text-fg">{entry.title}</span>
                <span
                  data-integrity={entry.integrity}
                  style={tonePillStyle(meta.tone)}
                  className="rounded-[var(--r-pill)] px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-3xs)] font-semibold"
                >
                  {entry.integrity}
                </span>
                <span className="font-mono text-[length:var(--t-2xs)] text-fg3">
                  {entry.subtype}
                </span>
                {entry.tamperReason ? (
                  <span
                    className="ml-auto font-mono text-[length:var(--t-2xs)] font-medium"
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
          className="px-[var(--s2u)] font-mono text-[length:var(--t-2xs)] text-fg3"
        >
          Displaying top {MAX_RENDERED_LIBRARY_ROWS} rows
        </p>
      ) : null}
    </section>
  );
}
