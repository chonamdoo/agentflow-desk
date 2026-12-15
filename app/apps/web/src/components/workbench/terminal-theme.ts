import type { ITheme } from "@xterm/xterm";
import { cssToSrgb, srgbToHex } from "@/lib/oklch";

export function readTerminalTheme(): ITheme {
  const root = document.documentElement;
  const dark = root.matches('.dark, [data-theme="dark"]');
  const style = getComputedStyle(root);
  const tokens = {
    background: "--s1",
    foreground: "--fg",
    cursor: "--fg",
    black: "--s3",
    white: "--fg2",
    brightBlack: "--fg3",
    brightWhite: "--fg",
    red: "--failed",
    green: "--done",
    yellow: "--needs",
    blue: "--tile-fg",
    magenta: "--taint",
    cyan: "--human",
  } as const satisfies Partial<Record<keyof ITheme, string>>;
  const theme: ITheme = {};
  for (const slot of Object.keys(tokens) as (keyof typeof tokens)[]) {
    const rgb = cssToSrgb(style.getPropertyValue(tokens[slot]));
    if (rgb) theme[slot] = srgbToHex(rgb);
  }
  if (!dark) {
    const gray = (channel: number) => srgbToHex([channel, channel, channel]);
    theme.black = gray(0);
    theme.white = gray(117 / 255);
    theme.brightWhite = gray(118 / 255);
  }
  if (theme.cursor) theme.selectionBackground = `${theme.cursor}40`;
  const ink = cssToSrgb(theme.foreground ?? "");
  const brightMix = 0.25;
  for (const slot of ["Red", "Green", "Yellow", "Blue", "Magenta", "Cyan"] as const) {
    const base = theme[slot.toLowerCase() as Lowercase<typeof slot>];
    const rgb = cssToSrgb(base ?? "");
    if (rgb && ink) {
      const mix = (i: 0 | 1 | 2) => rgb[i] + (ink[i] - rgb[i]) * brightMix;
      theme[`bright${slot}`] = srgbToHex([mix(0), mix(1), mix(2)]);
    } else {
      theme[`bright${slot}`] = base;
    }
  }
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
