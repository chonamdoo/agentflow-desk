import palette from "../../../../../design/tokens/preview.json";

import shellMetrics from "../../../../../design/tokens/web-shell.json";

export { shellMetrics };

export function glassDialogStyle(theme: "dark" | "light") {
  const colors = palette[theme];
  const { letterSpacing, shadowOffset, shadowBlur } = shellMetrics.glassDialog;
  return {
    backgroundColor: colors.glass,
    letterSpacing,
    boxShadow: `0 ${shadowOffset}px ${shadowBlur}px ${colors.shade}, inset 0 var(--border-hairline) 0 ${colors.shine}`,
    backdropFilter: `blur(${colors.blur}) saturate(${colors.saturation})`,
  };
}

export const homePalette = {
  "--home-mint-light": palette.light.mintSoft,
  "--home-mint-dark": palette.dark.mintSoft,
} as const;

export const sidebarPalette = {
  "--shell-sidebar-light": palette.light.sidebar,
  "--shell-sidebar-dark": palette.dark.sidebar,
} as const;

function actionColor(key: "disabledFill" | "disabledInk" | "brandHover") {
  return `light-dark(${palette.light[key]}, ${palette.dark[key]})`;
}

export const actionPalette = {
  colorScheme: "inherit",
  "--shell-disabled-fill": actionColor("disabledFill"),
  "--shell-disabled-ink": actionColor("disabledInk"),
  "--shell-brand-hover": actionColor("brandHover"),
} as const;
