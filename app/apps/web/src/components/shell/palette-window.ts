import { type CSSProperties, type KeyboardEvent, type RefObject, useMemo, useState } from "react";
import { flushSync } from "react-dom";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { paletteFilter } from "./palette-transcripts";

type RankedRow = { id: string; label: string; value?: string };

const rowValue = (row: RankedRow) => (row.value ?? row.label).trim();

type Ranked = { rows: readonly RankedRow[]; order: readonly string[] };

const UNRANKED: Ranked = { rows: [], order: [] };

function movedIds(rows: readonly RankedRow[], previous: readonly RankedRow[]): Set<string> {
  const places = new Map(previous.map((row, i) => [row.id, i]));
  const moved = new Set<string>();
  let last = -1;
  for (const { id } of rows) {
    const place = places.get(id) ?? last;
    if (place < last) moved.add(id);
    else last = place;
  }
  return moved;
}

function rank(rows: readonly RankedRow[], previous: Ranked, search: string): string[] {
  const scores = new Map(
    rows.map((row) => [row.id, search ? paletteFilter(rowValue(row), search) : 1]),
  );
  const score = (id: string) => scores.get(id) ?? 0;
  const byScore = (ids: string[]) => ids.sort((a, b) => score(b) - score(a));
  const moved = movedIds(rows, previous.rows);
  const kept = byScore(previous.order.filter((id) => score(id) > 0 && !moved.has(id)));
  const keptIds = new Set(kept);
  const before = new Map<string, string[]>();
  let added: string[] = [];
  for (const { id } of rows) {
    if (score(id) <= 0) continue;
    if (!keptIds.has(id)) {
      added.push(id);
    } else if (added.length > 0) {
      before.set(id, added);
      added = [];
    }
  }
  return byScore([...kept.flatMap((id) => [...(before.get(id) ?? []), id]), ...added]);
}

function sameRows(a: readonly RankedRow[], b: readonly RankedRow[]): boolean {
  return (
    a === b ||
    (a.length === b.length &&
      a.every((row, i) => {
        const other = b[i];
        return other !== undefined && row.id === other.id && rowValue(row) === rowValue(other);
      }))
  );
}

function mountedIds(state: { order: string[]; spare: string[]; limit: number }): string[] {
  return [...state.order.slice(0, state.limit), ...state.spare];
}

function selectedId(ranked: Ranked, list: HTMLElement | null): string | undefined {
  const value = list
    ?.querySelector('[cmdk-item][aria-selected="true"]')
    ?.getAttribute("data-value");
  const ids = new Set(ranked.rows.filter((row) => rowValue(row) === value).map((row) => row.id));
  return ranked.order.find((id) => ids.has(id));
}

function measureRow(list: HTMLElement | null): number {
  const known = Number.parseFloat(list?.style.getPropertyValue("--palette-row") ?? "");
  if (known > 0) return known;
  const height = list?.querySelector<HTMLElement>("[cmdk-item]")?.offsetHeight ?? 0;
  if (height > 0) list?.style.setProperty("--palette-row", `${height}px`);
  return height;
}

function rowsToViewEnd(list: HTMLElement | null): number {
  const rowHeight = measureRow(list);
  if (!list || !rowHeight) return 0;
  return Math.ceil((list.scrollTop + 2 * list.clientHeight) / rowHeight);
}

export function useRankedRows<T extends RankedRow>(
  rows: readonly T[],
  search: string,
  size: number,
  list: RefObject<HTMLElement | null>,
) {
  const [state, setState] = useState(() => ({
    rows: rows as readonly RankedRow[],
    search,
    order: rank(rows, UNRANKED, search),
    spare: [] as string[],
    limit: size,
  }));
  let current = state;
  if (state.search !== search || !sameRows(state.rows, rows)) {
    const order = rank(rows, state, search);
    const visible = new Set(order);
    const spare = mountedIds(state)
      .filter((id) => !visible.has(id))
      .slice(0, Math.max(0, size - order.length));
    const covered = rowsToViewEnd(list.current);
    const selected = order.indexOf(selectedId(state, list.current) ?? "") + 1;
    const limit =
      state.search === search
        ? Math.max(state.limit, selected, covered)
        : Math.max(size, Math.min(state.limit, covered));
    current = { rows, search, order, spare, limit };
    setState(current);
  }
  const byId = useMemo(() => new Map(rows.map((row) => [row.id, row])), [rows]);
  const { order, limit } = current;
  return {
    mounted: mountedIds(current).flatMap((id) => byId.get(id) ?? []),
    rest: Math.max(0, order.length - limit),
    grow: (count: number) =>
      setState((s) => ({ ...s, limit: s.limit + Math.max(size, Math.ceil(count)) })),
  };
}

export function windowGroupProps(name: string, rest: number) {
  return rest > 0
    ? {
        "data-more": name,
        "data-rest": rest,
        className: "after:block after:h-[calc(var(--palette-row,0px)*var(--palette-rest))]",
        style: { "--palette-rest": rest } as CSSProperties,
      }
    : {};
}

export function usePaletteWindow(
  list: RefObject<HTMLElement | null>,
  groups: Record<string, { grow: (count: number) => void }>,
) {
  const mountMore = (group: HTMLElement, count: number) =>
    flushSync(() => groups[group.dataset.more ?? ""]?.grow(count));

  const fillView = () => {
    const element = list.current;
    const rowHeight = measureRow(element);
    if (!element || !rowHeight) return;
    for (const group of element.querySelectorAll<HTMLElement>("[data-more]")) {
      const view = element.getBoundingClientRect();
      const end = group.getBoundingClientRect().bottom;
      const start = end - Number(group.dataset.rest) * rowHeight;
      const missing = view.bottom + view.height - start;
      if (missing > 0 && end > view.top - view.height / 2) mountMore(group, missing / rowHeight);
    }
  };

  const listRef = (element: HTMLElement | null) => {
    list.current = element;
    measureRow(element);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.defaultPrevented || isImeComposingEvent(event)) return;
    const { key, ctrlKey, metaKey, altKey } = event;
    const down = key === "ArrowDown" || (ctrlKey && (key === "n" || key === "j"));
    const up = key === "ArrowUp" || (ctrlKey && (key === "p" || key === "k"));
    const last = key === "End" || (down && metaKey);
    if (!last && !down && (!up || metaKey || altKey)) return;
    const rows = [
      ...event.currentTarget.querySelectorAll('[cmdk-item]:not([aria-disabled="true"])'),
    ];
    const selected = rows.findIndex((row) => row.getAttribute("aria-selected") === "true");
    const edge = last ? rows.length - 1 : down ? selected : selected - 1;
    const group = rows[edge]?.closest<HTMLElement>("[data-more]");
    if (group && !group.contains(rows[edge + 1] ?? null)) {
      mountMore(group, down && !last ? 1 : Number.POSITIVE_INFINITY);
    }
  };

  return { listRef, fillView, onKeyDown };
}
