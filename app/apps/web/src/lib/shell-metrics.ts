import palette from "../../../../../design/tokens/preview.json";

export { default as shellMetrics } from "../../../../../design/tokens/web-shell.json";

export const homePalette = {
  "--home-mint-light": palette.light.mintSoft,
  "--home-mint-dark": palette.dark.mintSoft,
} as const;

export const sidebarPalette = {
  "--shell-sidebar-light": palette.light.sidebar,
  "--shell-sidebar-dark": palette.dark.sidebar,
} as const;
