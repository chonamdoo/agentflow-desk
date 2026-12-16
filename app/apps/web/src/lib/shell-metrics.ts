import palette from "../../../../../design/tokens/preview.json";

export { default as shellMetrics } from "../../../../../design/tokens/web-shell.json";

export const sidebarPalette = {
  "--shell-sidebar-light": palette.light.sidebar,
  "--shell-sidebar-dark": palette.dark.sidebar,
} as const;
