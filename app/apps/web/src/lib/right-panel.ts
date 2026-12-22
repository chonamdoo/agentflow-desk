import type { Session } from "@codeden/contracts";
import {
  isInlinePanelOpen,
  type RightPanelLayout,
  resolveRightPanelLayout,
  useLayoutStore,
} from "@/stores/layout";
import { useViewport, useWindowWidth } from "./viewport";
import { useWorkBoard, type WorkBoardView } from "./work-tasks";

export interface RightPanelView {
  work: WorkBoardView;
  layout: RightPanelLayout;
  open: boolean;
}

function useRightPanelLayout(workList: boolean, inlineSidebar?: boolean): RightPanelLayout {
  const viewport = useViewport();
  const viewportWidth = useWindowWidth();
  const sidebarCollapsed = useLayoutStore((s) => s.sidebarCollapsed);
  const sidebarWidth = useLayoutStore((s) => s.sidebarWidth);
  const requestedRightWidth = useLayoutStore((s) => s.rightWidth);
  return resolveRightPanelLayout({
    viewportWidth,
    inlineSidebar: inlineSidebar ?? !viewport.drawerNav,
    sidebarCollapsed: viewport.railNav || sidebarCollapsed,
    sidebarWidth,
    requestedRightWidth,
    sheetPanels: viewport.sheetPanels,
    workList,
  });
}

export function useRightPanelView(session: Session | undefined): RightPanelView {
  const work = useWorkBoard(session);
  const layout = useRightPanelLayout(work.ownerId !== null);
  const sheetOpen = useLayoutStore((s) => s.rightSheetOpen && s.rightMode !== "inline");
  const inlineOpen = useLayoutStore(isInlinePanelOpen);
  return { work, layout, open: layout.mode === "sheet" ? sheetOpen : inlineOpen };
}
