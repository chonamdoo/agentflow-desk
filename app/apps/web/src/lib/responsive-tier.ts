export const NARA_TIER_BREAKPOINTS = [600, 860, 1180] as const;
export const NARA_SHORT_HEIGHT_MAX = 480;
export const NARA_ULTRA_COMPACT_HEIGHT_MAX = 380;

export type ResponsiveTier = "phone" | "narrow" | "medium" | "wide";

export interface ResponsiveMetrics {
  readonly width: number;
  readonly height: number;
  readonly coarse: boolean;
}

export interface ResponsiveSnapshot {
  readonly tier: ResponsiveTier;
  readonly widthTierIndex: 0 | 1 | 2 | 3;
  readonly isPhone: boolean;
  readonly isShortHeight: boolean;
  readonly isUltraCompactHeight: boolean;
  readonly drawerNav: boolean;
  readonly railNav: boolean;
  readonly sheetPanels: boolean;
  readonly showRightOverview: boolean;
}

export interface ResponsiveFoldState<TPanel extends string = string> {
  readonly rightOpen: boolean;
  readonly rightSheetOpen: boolean;
  readonly rightTab: TPanel;
  readonly savedRightPanel: TPanel | null;
  readonly navOpen: boolean;
}

export function resolveWidthTierIndex(width: number): 0 | 1 | 2 | 3 {
  if (width >= NARA_TIER_BREAKPOINTS[2]) return 3;
  if (width >= NARA_TIER_BREAKPOINTS[1]) return 2;
  if (width >= NARA_TIER_BREAKPOINTS[0]) return 1;
  return 0;
}

export function resolveWidthTier(width: number): ResponsiveTier {
  const index = resolveWidthTierIndex(width);
  if (index === 3) return "wide";
  if (index === 2) return "medium";
  if (index === 1) return "narrow";
  return "phone";
}

export function resolveResponsiveSnapshot({
  width,
  height,
  coarse,
}: ResponsiveMetrics): ResponsiveSnapshot {
  const widthTierIndex = resolveWidthTierIndex(width);
  const tier = resolveWidthTier(width);
  const isShortHeight = height < NARA_SHORT_HEIGHT_MAX;
  const isUltraCompactHeight = height <= NARA_ULTRA_COMPACT_HEIGHT_MAX;
  const isPhone = widthTierIndex === 0 || isShortHeight;
  const drawerNav = isPhone || widthTierIndex === 1;
  const railNav = false;
  const sheetPanels = isPhone || widthTierIndex < 3 || (coarse && widthTierIndex < 3);
  const showRightOverview = !isPhone && widthTierIndex === 3;
  return {
    tier,
    widthTierIndex,
    isPhone,
    isShortHeight,
    isUltraCompactHeight,
    drawerNav,
    railNav,
    sheetPanels,
    showRightOverview,
  };
}

export function stepResponsiveShellFold<TPanel extends string>(
  prev: ResponsiveSnapshot,
  next: ResponsiveSnapshot,
  state: ResponsiveFoldState<TPanel>,
  options: {
    readonly canRestoreRightPanel?: boolean;
    readonly preserveInlineRight?: boolean;
    readonly preserveChanged?: boolean;
    readonly preserveSideChatSheet?: boolean;
  } = {},
): ResponsiveFoldState<TPanel> {
  const preserveChanged = Boolean(options.preserveChanged);
  if (
    !preserveChanged &&
    prev.widthTierIndex === next.widthTierIndex &&
    prev.isShortHeight === next.isShortHeight
  ) {
    return state;
  }

  let { rightOpen, rightSheetOpen, rightTab, savedRightPanel, navOpen } = state;
  const canRestore = options.canRestoreRightPanel ?? true;
  const preserveInlineRight = Boolean(options.preserveInlineRight && !next.isPhone);
  const preserveSideChat = Boolean(options.preserveSideChatSheet && !next.isShortHeight);
  const tierChanged = prev.widthTierIndex !== next.widthTierIndex;

  if (tierChanged) {
    navOpen = false;
    if (preserveSideChat) {
      rightSheetOpen = next.sheetPanels;
      rightOpen = true;
    } else {
      rightSheetOpen = false;
      if (
        !preserveInlineRight &&
        !(prev.isPhone && next.isPhone) &&
        next.widthTierIndex < prev.widthTierIndex
      ) {
        if (rightOpen) {
          savedRightPanel = rightTab;
          rightOpen = false;
        }
      }
    }
  } else if (preserveChanged && !preserveInlineRight && !next.isPhone && rightOpen) {
    savedRightPanel = rightTab;
    rightOpen = false;
  }

  if (next.isShortHeight !== prev.isShortHeight) {
    navOpen = false;
    rightSheetOpen = false;
    if (!preserveInlineRight && next.isShortHeight && rightOpen && savedRightPanel === null) {
      savedRightPanel = rightTab;
      rightOpen = false;
    }
  }

  if (
    !next.isPhone &&
    (next.widthTierIndex === 3 || preserveInlineRight) &&
    savedRightPanel !== null &&
    canRestore
  ) {
    rightTab = savedRightPanel;
    rightOpen = true;
    rightSheetOpen = false;
    savedRightPanel = null;
  }

  return {
    rightOpen,
    rightSheetOpen,
    rightTab,
    savedRightPanel,
    navOpen,
  };
}
