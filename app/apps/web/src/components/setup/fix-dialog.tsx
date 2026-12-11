import type { SetupCheck } from "@codeden/contracts";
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
  check: Pick<SetupCheck, "label" | "fix"> | null;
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
