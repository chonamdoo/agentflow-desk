import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, it } from "vitest";
import { readTerminalTheme, watchTerminalTheme } from "@/components/workbench/terminal-theme";
import { cssToSrgb, srgbToHex } from "@/lib/oklch";

function color(value?: string) {
  const rgb = cssToSrgb(value ?? "");
  if (!rgb) throw new Error(`Invalid terminal color ${value}`);
  return rgb;
}

function linear(c: number) {
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance(hex?: string) {
  const [r, g, b] = color(hex);
  return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
}

it("preserves ANSI contrast and the rose palette when switching themes", async () => {
  const css = document.createElement("style");
  css.textContent = readFileSync(
    resolve(import.meta.dirname, "../src/styles/generated-tokens.css"),
    "utf8",
  );
  document.head.append(css);
  const root = document.documentElement;
  const originalDark = root.classList.contains("dark");
  let palette = readTerminalTheme();
  const stop = watchTerminalTheme((next) => { palette = next; });
  try {
    for (const dark of [!originalDark, originalDark, !originalDark]) {
      root.classList.toggle("dark", dark);
      const style = getComputedStyle(root);
      await Promise.resolve();
      expect(palette.background).toEqual(srgbToHex(color(style.getPropertyValue("--s1"))));
      for (const swatch of [palette.white, palette.brightWhite]) {
        const a = luminance(swatch);
        const b = luminance(palette.background);
        expect((Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)).toBeGreaterThanOrEqual(4.5);
      }
      const contrast = (luminance(palette.white) + 0.05) / (luminance(palette.black) + 0.05);
      expect(contrast).toBeGreaterThanOrEqual(4.5);
      expect(palette.magenta).toBe(srgbToHex(color(style.getPropertyValue("--taint"))));
      const [r, g, b] = color(palette.brightMagenta);
      expect(r).toBeGreaterThan(b);
      expect(b).toBeGreaterThan(g);
    }
  } finally {
    stop();
    root.classList.toggle("dark", originalDark);
    css.remove();
  }
});
