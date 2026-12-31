import type { SetupCheck } from "@codeden/contracts";
import { useRef } from "react";
import { toast } from "sonner";
import { TerminalView } from "@/components/on-demand";
import { Button } from "@/components/ui/design-system";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { isFocusLostToDocument, isSafelyFocusable } from "@/lib/focus-safety";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useRecheckSetup } from "@/lib/queries";
import { type SetupFix, useSetupFixStore } from "@/stores/setup-fix";

export const fixLabelKey: Record<NonNullable<SetupCheck["fix"]>["kind"], MessageKey> = {
  install: "setup.fix.install",
  login: "setup.fix.login",
  upgrade: "setup.fix.upgrade",
  configure: "setup.fix.configure",
};

function findTerminalFocusTarget(container: HTMLElement | null): HTMLElement | null {
  if (!container) return null;
  const target = container.querySelector<HTMLElement>(".xterm-helper-textarea");
  return isSafelyFocusable(target) ? target : null;
}

export function SetupFixDialog({
  check,
  onClose,
}: {
  check: SetupFix | null;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const open = check !== null;
  const dialogRef = useRef<HTMLDivElement>(null);
  const terminalContainerRef = useRef<HTMLDivElement>(null);
  const openerRef = useRef<HTMLElement | null>(null);

  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        ref={dialogRef}
        className="sm:max-w-2xl"
        onOpenAutoFocus={(event) => {
          const dialog =
            event.currentTarget instanceof HTMLElement ? event.currentTarget : dialogRef.current;
          const active = typeof document !== "undefined" ? document.activeElement : null;
          openerRef.current =
            active instanceof HTMLElement &&
            active !== document.body &&
            active !== document.documentElement &&
            !dialog?.contains(active)
              ? active
              : null;
          event.preventDefault();
          const terminalTarget = findTerminalFocusTarget(terminalContainerRef.current);
          if (terminalTarget) {
            terminalTarget.focus({ preventScroll: true });
            return;
          }
          dialog?.focus({ preventScroll: true });
        }}
        onCloseAutoFocus={(event) => {
          const content = event.currentTarget;
          if (
            content instanceof Element &&
            content.isConnected &&
            content.getAttribute("data-state") !== "closed"
          ) {
            event.preventDefault();
            return;
          }
          const opener = openerRef.current;
          openerRef.current = null;
          if (!opener) return;
          event.preventDefault();
          if (isFocusLostToDocument() && isSafelyFocusable(opener)) {
            opener.focus({ preventScroll: true });
          }
        }}
      >
        <DialogHeader>
          <DialogTitle>
            {check?.fix ? t(fixLabelKey[check.fix.kind]) : ""} · {check?.label}
          </DialogTitle>
          <DialogDescription>
            {check?.fix?.kind === "login" ? t("setup.fixLoginDesc") : t("setup.fixCommandDesc")}
          </DialogDescription>
        </DialogHeader>
        <div
          ref={terminalContainerRef}
          className="h-64 overflow-hidden rounded-lg border border-border"
        >
          {check && (
            <TerminalView sessionId={null} command={check.fix?.command} ephemeral focusInDialog />
          )}
        </div>
        <div className="flex items-center justify-between">
          {check?.fix?.url ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => check.fix?.url && platform.openExternal(check.fix.url)}
            >
              {t("setup.installGuide")}
            </Button>
          ) : (
            <span />
          )}
          <Button onClick={onClose}>{t("setup.doneRecheck")}</Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

export function SetupFixDialogHost() {
  const { t } = useI18n();
  const fixing = useSetupFixStore((s) => s.fixing);
  const recheck = useRecheckSetup();
  const close = () => {
    const { close, onRechecked } = useSetupFixStore.getState();
    close();
    recheck.mutate(undefined, {
      onSuccess: onRechecked,
      onError: (e) => toast.error(t("setup.recheckError"), { description: (e as Error).message }),
    });
  };
  return <SetupFixDialog check={fixing} onClose={close} />;
}
