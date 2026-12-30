import { type KeyboardEvent, type UIEvent, useMemo, useState } from "react";
import { flushSync } from "react-dom";
import { paletteFilter } from "./palette-transcripts";

type RankedRow = { id: string; label: string; value?: string };

const rowValue = (row: RankedRow) => (row.value ?? row.label).trim();

function rank(rows: readonly RankedRow[], previous: readonly string[], search: string): string[] {
  const scores = new Map(
    rows.map((row) => [row.id, search ? paletteFilter(rowValue(row), search) : 1]),
  );
  const score = (id: string) => scores.get(id) ?? 0;
  const byScore = (ids: string[]) => ids.sort((a, b) => score(b) - score(a));
  const kept = byScore(previous.filter((id) => score(id) > 0));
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

export function useRankedRows<T extends RankedRow>(
  rows: readonly T[],
  search: string,
  size: number,
) {
  const [state, setState] = useState(() => ({
    rows: rows as readonly RankedRow[],
    search,
    order: rank(rows, [], search),
    spare: [] as string[],
    limit: size,
  }));
  let current = state;
  if (state.search !== search || !sameRows(state.rows, rows)) {
    const order = rank(rows, state.order, search);
    const visible = new Set(order);
    const spare = mountedIds(state)
      .filter((id) => !visible.has(id))
      .slice(0, Math.max(0, size - order.length));
    const limit = state.search === search ? state.limit : size;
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
        style: { marginBottom: `calc(var(--palette-row, 0px) * ${rest})` },
      }
    : {};
}

export function measurePaletteRow(list: HTMLElement | null) {
  if (!list || list.style.getPropertyValue("--palette-row")) return;
  const row = list.querySelector<HTMLElement>("[cmdk-item]");
  if (row) list.style.setProperty("--palette-row", `${row.offsetHeight}px`);
}

export function usePaletteWindow(grow: Record<string, (count: number) => void>) {
  const mountMore = (group: HTMLElement, count: number) =>
    flushSync(() => grow[group.dataset.more ?? ""]?.(count));

  const onScroll = (event: UIEvent<HTMLElement>) => {
    const list = event.currentTarget;
    const view = list.getBoundingClientRect();
    const rowHeight = Number.parseFloat(list.style.getPropertyValue("--palette-row"));
    if (!rowHeight) return;
    for (const group of list.querySelectorAll<HTMLElement>("[data-more]")) {
      const start = group.getBoundingClientRect().bottom;
      const end = start + Number.parseFloat(getComputedStyle(group).marginBottom);
      const missing = view.bottom + view.height - start;
      if (missing > 0 && end > view.top - view.height / 2) mountMore(group, missing / rowHeight);
    }
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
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

  return { onScroll, onKeyDown };
}
