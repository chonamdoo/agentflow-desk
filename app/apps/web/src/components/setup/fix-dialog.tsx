import type { SetupCheck } from "@codeden/contracts";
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

export function SetupFixDialog({
  check,
  onClose,
}: {
  check: SetupFix | null;
  onClose: () => void;
}) {
  const { t } = useI18n();
  return (
    <Dialog open={check !== null} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>
            {check?.fix ? t(fixLabelKey[check.fix.kind]) : ""} · {check?.label}
          </DialogTitle>
          <DialogDescription>
            {check?.fix?.kind === "login" ? t("setup.fixLoginDesc") : t("setup.fixCommandDesc")}
          </DialogDescription>
        </DialogHeader>
        <div className="h-64 overflow-hidden rounded-lg border border-border">
          {check && <TerminalView sessionId={null} command={check.fix?.command} ephemeral />}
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
