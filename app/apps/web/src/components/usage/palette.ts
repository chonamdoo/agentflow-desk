/**
 * Categorical series colors, validated for colour-vision deficiency on adjacent pairs in both
 * themes (each theme has its own steps). A ninth value is never a new hue: it folds into the
 * neutral "Other" series.
 */
export const SERIES_COLORS: { light: string; dark: string }[] = [
  { light: "#2a78d6", dark: "#3987e5" },
  { light: "#eb6834", dark: "#d95926" },
  { light: "#1baf7a", dark: "#199e70" },
  { light: "#eda100", dark: "#c98500" },
  { light: "#e87ba4", dark: "#d55181" },
  { light: "#008300", dark: "#008300" },
  { light: "#6250d6", dark: "#9085e9" },
  { light: "#e34948", dark: "#e66767" },
];

export const OTHER_COLOR = { light: "#a3a29c", dark: "#6b6a65" };

function hashSlot(key: string): number {
  let hash = 2166136261;
  for (let i = 0; i < key.length; i++) {
    hash ^= key.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0) % SERIES_COLORS.length;
}

/**
 * A color slot per key. With `stable`, the first eight unique keys receive collision-free
 * hash slots in sorted order so provider colors stay identical regardless of input order;
 * otherwise values take palette order (largest first). The ninth value onwards is "Other".
 */
export function colorSlots(
  keys: string[],
  options?: { readonly stable?: boolean },
): Map<string, number> {
  const out = new Map<string, number>();
  const taken = new Set<number>();
  if (options?.stable) {
    const limited = [...new Set(keys)]
      .filter((key) => key !== "__other")
      .slice(0, SERIES_COLORS.length);
    const sorted = [...limited].sort((a, b) => a.localeCompare(b));
    for (const key of sorted) {
      let slot = hashSlot(key);
      while (taken.has(slot)) {
        slot = (slot + 1) % SERIES_COLORS.length;
      }
      out.set(key, slot);
      taken.add(slot);
    }
    return out;
  }
  let next = 0;
  for (const key of keys) {
    if (out.has(key) || key === "__other") continue;
    if (next >= SERIES_COLORS.length) break;
    out.set(key, next);
    taken.add(next);
    next++;
  }
  return out;
}
