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

function compareAscii(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * A color slot per key. With `stable`, registered keys in `orderedIds` keep their server
 * registration index (adjacent validated contrast pairs), and remaining keys take free slots
 * in deterministic ASCII order regardless of input order. Otherwise values take palette order
 * (largest first). The ninth value onwards is "Other".
 */
export function colorSlots(
  keys: string[],
  options?: { readonly stable?: boolean; readonly orderedIds?: readonly string[] },
): Map<string, number> {
  const out = new Map<string, number>();
  const taken = new Set<number>();
  if (options?.stable) {
    const limited = [...new Set(keys)]
      .filter((key) => key !== "__other")
      .slice(0, SERIES_COLORS.length);
    const limitedSet = new Set(limited);
    const orderedIds = options.orderedIds ?? [];
    for (let i = 0; i < orderedIds.length && i < SERIES_COLORS.length; i++) {
      const id = orderedIds[i];
      if (id !== undefined && limitedSet.has(id) && !out.has(id) && !taken.has(i)) {
        out.set(id, i);
        taken.add(i);
      }
    }
    const remaining = limited.filter((key) => !out.has(key)).sort(compareAscii);
    let next = 0;
    for (const key of remaining) {
      while (taken.has(next) && next < SERIES_COLORS.length) next++;
      if (next >= SERIES_COLORS.length) break;
      out.set(key, next);
      taken.add(next);
      next++;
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
