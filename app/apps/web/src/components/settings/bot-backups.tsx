import type { BotBackup } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, DatabaseBackup } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { describeRequestError, deviceRefusal } from "@/lib/request-error";
import { SettingsSection } from "./settings-ui";

const backupsKey = ["bots", "backups"] as const;

const ERRORS = {
  local_confirmation_required: "settings.backup.ownerOnly",
  host_boot_hold: "settings.backup.hostHeld",
  host_mode_blocked: "settings.backup.hostHeld",
  backup_not_found: "settings.backup.missing",
  invalid_backup_file: "settings.backup.invalid",
  insufficient_storage: "settings.backup.noSpace",
} as const satisfies Record<string, MessageKey>;

function RestoreDialog({ backup, onClose }: { backup: BotBackup; onClose: () => void }) {
  const client = useClient();
  const { t } = useI18n();
  const check = useMutation({
    networkMode: "always",
    mutationFn: () => client.botBackups.checkRestore(backup.fileName),
  });
  const command = `af-desk-host host restore --backup ${backup.fileName}`;

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(command);
      toast.success(t("settings.backup.copied"));
    } catch {
      toast.error(t("settings.backup.copyFailed"));
    }
  };

  return (
    <AlertDialog open onOpenChange={(open) => !open && !check.isPending && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {t(check.isSuccess ? "settings.backup.readyTitle" : "settings.backup.confirmTitle")}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {t(check.isSuccess ? "settings.backup.readyBody" : "settings.backup.confirmBody")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <p className="font-mono text-xs break-all text-fg2">{backup.fileName}</p>
        {check.isSuccess ? (
          <>
            <pre
              className="term overflow-x-auto text-xs whitespace-pre-wrap break-all"
              data-testid="backup-restore-command"
            >
              {command}
            </pre>
            <p className="t-2xs text-fg3">{t("settings.backup.homeHint")}</p>
          </>
        ) : (
          <ul className="list-disc space-y-[var(--s1u)] pl-[var(--s4u)] text-xs text-fg2">
            <li>{t("settings.backup.effectData")}</li>
            <li>{t("settings.backup.effectRoutines")}</li>
            <li>{t("settings.backup.effectApprovals")}</li>
            <li>{t("settings.backup.effectStop")}</li>
          </ul>
        )}
        {check.error && (
          <p role="alert" className="text-xs break-words text-failed">
            {describeRequestError(check.error, t, ERRORS)}
          </p>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={check.isPending}>
            {t(check.isSuccess ? "settings.backup.close" : "settings.backup.cancel")}
          </AlertDialogCancel>
          {check.isSuccess ? (
            <Button type="button" onClick={() => void copy()}>
              <Copy className="mr-1.5 size-3.5" />
              {t("settings.backup.copy")}
            </Button>
          ) : (
            <Button
              type="button"
              variant="destructive"
              disabled={check.isPending}
              onClick={() => check.mutate()}
            >
              {t(check.isPending ? "settings.backup.checking" : "settings.backup.confirm")}
            </Button>
          )}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

export function BotBackupsSettings() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t, lang } = useI18n();
  const [restoring, setRestoring] = useState<BotBackup | null>(null);
  const backups = useQuery({
    networkMode: "always",
    refetchOnReconnect: "always",
    queryKey: backupsKey,
    queryFn: () => client.botBackups.list(),
    retry: false,
  });
  const create = useMutation({
    networkMode: "always",
    mutationFn: () => client.botBackups.create(),
    onSuccess: () => toast.success(t("settings.backup.created")),
    onSettled: () => queryClient.invalidateQueries({ queryKey: backupsKey }),
  });
  const failure = create.error ?? backups.error;

  return (
    <SettingsSection
      title={t("settings.backup.title")}
      description={t("settings.backup.description")}
      testId="settings-bot-backups"
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s3u)] p-[var(--s4u)]">
        <p className="t-2xs max-w-[60ch] text-fg3">{t("settings.backup.keep")}</p>
        <Button type="button" size="sm" disabled={create.isPending} onClick={() => create.mutate()}>
          <DatabaseBackup className="mr-1.5 size-3.5" />
          {t(create.isPending ? "settings.backup.creating" : "settings.backup.create")}
        </Button>
      </div>
      {failure && (
        <div role="alert" className="space-y-[var(--s2u)] p-[var(--s4u)]">
          <p className="text-xs break-words text-failed">
            {describeRequestError(failure, t, ERRORS)}
          </p>
          {backups.isError && !deviceRefusal(backups.error) && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              onClick={() => void backups.refetch()}
            >
              {t("request.retry")}
            </Button>
          )}
        </div>
      )}
      {backups.isPending ? (
        <p role="status" className="p-[var(--s4u)] text-xs text-fg3">
          {t("settings.backup.loading")}
        </p>
      ) : backups.data?.backups.length === 0 ? (
        <p className="p-[var(--s4u)] text-xs text-fg3">{t("settings.backup.empty")}</p>
      ) : (
        backups.data && (
          <ul
            aria-label={t("settings.backup.title")}
            className="divide-y divide-[var(--line-subtle)]"
          >
            {backups.data.backups.map((backup) => (
              <li
                key={backup.fileName}
                className="flex flex-wrap items-center justify-between gap-[var(--s2u)] p-[var(--s4u)]"
              >
                <div className="min-w-0 flex-1">
                  <p className="font-mono text-xs break-all text-fg">{backup.fileName}</p>
                  <p className="t-2xs mt-[var(--s1u)] text-fg3">
                    {[
                      backup.modifiedAt ? new Date(backup.modifiedAt).toLocaleString(lang) : null,
                      formatBytes(backup.byteLen),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                </div>
                {backup.ok ? (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    aria-label={t("settings.backup.restoreNamed", { name: backup.fileName })}
                    onClick={() => setRestoring(backup)}
                  >
                    {t("settings.backup.restore")}
                  </Button>
                ) : (
                  <Chip tone="failed">{t("settings.backup.damaged")}</Chip>
                )}
              </li>
            ))}
          </ul>
        )
      )}
      {restoring && <RestoreDialog backup={restoring} onClose={() => setRestoring(null)} />}
    </SettingsSection>
  );
}
