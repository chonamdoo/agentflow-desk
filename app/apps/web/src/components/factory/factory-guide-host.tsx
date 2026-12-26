import { useCallback, useState } from "react";
import { lazyComponent, ReloadPrompt } from "@/components/common/lazy-component";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { useFactoryGuideStore } from "@/stores/factory-guide";

function GuideLoadErrorSheet() {
  const open = useFactoryGuideStore((s) => s.open);
  const hide = useFactoryGuideStore((s) => s.hide);
  const restoreOpener = useFactoryGuideStore((s) => s.restoreOpener);
  return (
    <Sheet open={open} onOpenChange={(next) => !next && hide()}>
      <SheetContent
        side="right"
        className="gap-0 p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-3xl"
        data-testid="factory-guide-error"
        onCloseAutoFocus={restoreOpener}
      >
        <SheetHeader className="shrink-0 border-b border-border pr-12">
          <SheetTitle>How the factory loop works</SheetTitle>
          <SheetDescription>
            The software factory and the dark factory, step by step.
          </SheetDescription>
        </SheetHeader>
        <div className="flex min-h-0 flex-1 items-center justify-center">
          <ReloadPrompt />
        </div>
      </SheetContent>
    </Sheet>
  );
}

function createGuideSheet(onChunkError: () => void) {
  return lazyComponent(
    () => import("@/components/factory/factory-guide").then((m) => m.FactoryGuideSheet),
    null,
    <GuideLoadErrorSheet />,
    onChunkError,
  );
}

export function FactoryGuideHost() {
  const open = useFactoryGuideStore((s) => s.open);
  const [opened, setOpened] = useState(open);
  const [prevOpen, setPrevOpen] = useState(open);
  const [failed, setFailed] = useState(false);
  const onChunkError = useCallback(() => setFailed(true), []);
  const [GuideSheet, setGuideSheet] = useState(() => createGuideSheet(onChunkError));
  if (open !== prevOpen) {
    setPrevOpen(open);
    if (open) {
      if (!opened) setOpened(true);
      if (failed) {
        setFailed(false);
        setGuideSheet(() => createGuideSheet(onChunkError));
      }
    }
  }
  return opened ? <GuideSheet /> : null;
}
