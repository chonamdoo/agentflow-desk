import { Toaster } from "@/components/ui/sonner";
import { toasterLayout } from "@/lib/toast-placement";
import { useUiStore } from "@/stores/ui";

export function AppToaster() {
  const composer = useUiStore((s) => s.composerBounds);
  const question = useUiStore((s) => s.questionBounds);
  const layout = toasterLayout(composer, question);
  return (
    <Toaster
      position={layout.position}
      visibleToasts={layout.compactTop ? 1 : 3}
      expand={false}
      className={layout.compactTop ? "toaster group toaster-compact-top" : "toaster group"}
      offset={layout.offset}
      mobileOffset={layout.mobileOffset}
    />
  );
}
