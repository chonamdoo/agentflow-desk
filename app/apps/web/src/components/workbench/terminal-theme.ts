import type { ITheme } from "@xterm/xterm";
import { cssToSrgb, srgbToHex } from "@/lib/oklch";

const TERMINAL_TOKENS = {
  background: "--s1",
  foreground: "--fg",
  cursor: "--ember",
  cursorAccent: "--s1",
  black: "--term-black",
  red: "--term-red",
  green: "--term-green",
  yellow: "--term-yellow",
  blue: "--term-blue",
  magenta: "--term-magenta",
  cyan: "--term-cyan",
  white: "--term-white",
  brightBlack: "--term-bright-black",
  brightRed: "--term-bright-red",
  brightGreen: "--term-bright-green",
  brightYellow: "--term-bright-yellow",
  brightBlue: "--term-bright-blue",
  brightMagenta: "--term-bright-magenta",
  brightCyan: "--term-bright-cyan",
  brightWhite: "--term-bright-white",
} as const satisfies Partial<Record<keyof ITheme, string>>;

export function readTerminalTheme(): ITheme {
  const style = getComputedStyle(document.documentElement);
  const theme: ITheme = {};
  for (const slot of Object.keys(TERMINAL_TOKENS) as (keyof typeof TERMINAL_TOKENS)[]) {
    const rgb = cssToSrgb(style.getPropertyValue(TERMINAL_TOKENS[slot]));
    if (rgb) theme[slot] = srgbToHex(rgb);
  }
  if (theme.cursor) theme.selectionBackground = `${theme.cursor}40`;
  return theme;
}

export function watchTerminalTheme(update: (theme: ITheme) => void) {
  const observer = new MutationObserver(() => update(readTerminalTheme()));
  observer.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["class", "data-theme"],
  });
  return () => observer.disconnect();
}
