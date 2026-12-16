import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { ITheme } from "@xterm/xterm";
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

function contrast(a?: string, b?: string) {
  const x = luminance(a);
  const y = luminance(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

const FOREGROUND_SLOTS = [
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const satisfies readonly (keyof ITheme)[];

function cssName(slot: string) {
  return `--term-${slot.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}`;
}

it("reads every ANSI slot from terminal tokens with readable colors and cursor in both themes", async () => {
  const css = document.createElement("style");
  css.textContent = readFileSync(
    resolve(import.meta.dirname, "../src/styles/generated-tokens.css"),
    "utf8",
  );
  document.head.append(css);
  const root = document.documentElement;
  const originalDark = root.classList.contains("dark");
  let palette = readTerminalTheme();
  const stop = watchTerminalTheme((next) => {
    palette = next;
  });
  try {
    for (const dark of [!originalDark, originalDark, !originalDark]) {
      root.classList.toggle("dark", dark);
      const style = getComputedStyle(root);
      await Promise.resolve();
      expect(palette.background).toEqual(srgbToHex(color(style.getPropertyValue("--s1"))));
      for (const slot of ["black", ...FOREGROUND_SLOTS] as const) {
        expect(palette[slot]).toBe(srgbToHex(color(style.getPropertyValue(cssName(slot)))));
      }
      for (const slot of FOREGROUND_SLOTS) {
        expect(contrast(palette[slot], palette.background)).toBeGreaterThanOrEqual(4.5);
      }
      expect(palette.foreground).toBe(srgbToHex(color(style.getPropertyValue("--fg"))));
      expect(contrast(palette.foreground, palette.background)).toBeGreaterThanOrEqual(4.5);
      for (const [normal, bright] of [
        ["red", "brightRed"],
        ["green", "brightGreen"],
        ["yellow", "brightYellow"],
        ["blue", "brightBlue"],
        ["magenta", "brightMagenta"],
        ["cyan", "brightCyan"],
      ] as const) {
        expect(contrast(palette[normal], palette[bright])).toBeGreaterThanOrEqual(1.15);
      }
      expect(contrast(palette.white, palette.brightBlack)).toBeGreaterThanOrEqual(1.5);
      expect(contrast(palette.white, palette.black)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(palette.white, palette.brightWhite)).toBeGreaterThanOrEqual(1.5);
      expect(contrast(palette.cursor, palette.cursorAccent)).toBeGreaterThanOrEqual(4.5);
      expect(palette.blue).not.toBe(srgbToHex(color(style.getPropertyValue("--tile-fg"))));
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
