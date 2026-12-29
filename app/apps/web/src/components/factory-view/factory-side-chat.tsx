import { useCallback } from "react";
import { useRoleSession } from "@/components/orchestration/role-chat";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { RightPanel } from "@/components/workbench/right-panel";
import { useI18n } from "@/lib/i18n";
import {
  focusParentAfterSheet,
  keepOpenOnToast,
  rememberSheetOpener,
  useToggleRightPanel,
} from "@/lib/side-chat";
import { RIGHT, useLayoutStore } from "@/stores/layout";
import { useChatColumn, useWide } from "./hooks";

export function FactorySideChat({ projectId }: { projectId: string }) {
  const { t, lang } = useI18n();
  const sessionId = useRoleSession("pm", projectId)?.id;
  const parentId = useLayoutStore((s) => s.sideChat?.parentSessionId);
  const childOwnerId = useLayoutStore((s) => s.childThread?.sessionId);
  const columnOpen = useLayoutStore((s) => s.rightOpen);
  const sheetOpen = useLayoutStore((s) => s.rightSheetOpen);
  const togglePanel = useToggleRightPanel();
  const column = useChatColumn();
  const wide = useWide();
  const holdPanel = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      const layout = useLayoutStore.getState();
      layout.setActiveRightSessionId(sessionId ?? null);
      layout.setShellSessionId(sessionId ?? null);
      return () => useLayoutStore.getState().setShellSessionId(null);
    },
    [sessionId],
  );
  const hasSideChat = parentId === sessionId;
  const asked = sessionId && (hasSideChat || childOwnerId === sessionId) ? sessionId : null;
  return (
    <div ref={holdPanel} className="flex shrink-0">
      {asked && column && columnOpen && (
        <div className="flex" style={{ width: RIGHT.min }}>
          <RightPanel sessionId={asked} width={RIGHT.min} allowCloseButton />
        </div>
      )}
      {asked && !column && (
        <Sheet open={sheetOpen} onOpenChange={(open) => togglePanel(open, asked)}>
          <SheetContent
            side={wide ? "right" : "bottom"}
            showCloseButton={false}
            onOpenAutoFocus={rememberSheetOpener}
            onCloseAutoFocus={(event) =>
              focusParentAfterSheet(event, hasSideChat ? (asked ?? undefined) : undefined)
            }
            onInteractOutside={keepOpenOnToast}
            className="gap-0 p-0 data-[side=bottom]:h-[85dvh] data-[side=bottom]:rounded-t-2xl data-[side=right]:w-[min(26rem,90vw)] data-[side=right]:sm:max-w-none"
          >
            <SheetTitle className="sr-only">
              {hasSideChat ? t("sideChat.title") : lang === "ko" ? "서브에이전트" : "Subagent"}
            </SheetTitle>
            <SheetDescription className="sr-only">
              {t(hasSideChat ? "sideChat.readOnly" : "childThread.talkElsewhere")}
            </SheetDescription>
            <RightPanel sessionId={asked} width="100%" allowCloseButton />
          </SheetContent>
        </Sheet>
      )}
    </div>
  );
}
