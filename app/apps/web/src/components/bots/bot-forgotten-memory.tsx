import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import {
  ForgottenMemoryError,
  type ForgottenNote,
  listForgottenMemory,
  restoreForgottenNote,
} from "./forgotten-memory-api";

const ERRORS: Readonly<Record<string, MessageKey>> = {
  local_confirmation_required: "bots.forgotten.localOnly",
  forbidden: "bots.forgotten.localOnly",
  readonly_forbidden: "bots.forgotten.localOnly",
  unforget_not_eligible: "bots.forgotten.gone",
  active_limit_exceeded: "bots.forgotten.full",
  secret_detected: "bots.forgotten.secret",
  host_boot_hold: "bots.forgotten.hostHeld",
  host_mode_blocked: "bots.forgotten.hostHeld",
  capability_unavailable: "bots.forgotten.off",
};

const STATUS_HINT: Readonly<Partial<Record<ForgottenNote["status"], MessageKey>>> = {
  pending: "bots.forgotten.needsApproval",
  quarantined: "bots.forgotten.needsApproval",
  expired: "bots.forgotten.expired",
};

export interface BotForgottenMemoryProps {
  readonly botId: string;
  readonly noteCount: number;
  readonly locked: boolean;
  readonly onRestored?: () => void;
}

export function BotForgottenMemory(props: BotForgottenMemoryProps) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const available = isCapabilityAvailable(useCapabilities(), "bots.memory_restore_review");
  if (!available) return null;
  return (
    <details
      open={open}
      onToggle={(event) => {
        event.stopPropagation();
        setOpen(event.currentTarget.open);
      }}
      data-testid="bot-forgotten-memory"
      className="mt-3 border-t border-[var(--line)] pt-2"
    >
      <summary className="cursor-pointer text-xs font-semibold text-foreground">
        {t("bots.forgotten.title")}
      </summary>
      {open ? <ForgottenList {...props} /> : null}
    </details>
  );
}

function ForgottenList({ botId, noteCount, locked, onRestored }: BotForgottenMemoryProps) {
  const { t, lang } = useI18n();
  const queryClient = useQueryClient();
  const forgotten = useQuery({
    queryKey: ["bot-memory", botId, "forgotten", noteCount],
    queryFn: ({ signal }) => listForgottenMemory(botId, signal),
    placeholderData: keepPreviousData,
    refetchOnMount: "always",
    retry: false,
  });
  const restore = useMutation({
    mutationFn: restoreForgottenNote,
    onSuccess: () => onRestored?.(),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["bot-memory", botId] }),
  });
  const reasonOf = (error: Error, fallback: MessageKey) =>
    (error instanceof ForgottenMemoryError && ERRORS[error.code]) || fallback;

  if (forgotten.isPending) {
    return (
      <p role="status" className="mt-2 text-xs text-muted-foreground">
        {t("bots.forgotten.loading")}
      </p>
    );
  }
  if (forgotten.isError) {
    const reason = reasonOf(forgotten.error, "bots.forgotten.loadFailed");
    return (
      <div role="alert" className="mt-2 flex flex-wrap items-center gap-2 text-xs">
        <p className="min-w-0 flex-1 text-destructive">{t(reason)}</p>
        {reason === "bots.forgotten.localOnly" ? null : (
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => void forgotten.refetch()}
          >
            {t("inbox.tryAgain")}
          </Button>
        )}
      </div>
    );
  }

  const { notes, backups, unreadable } = forgotten.data;
  const busy = restore.isPending || forgotten.isFetching;
  return (
    <div className="mt-2 flex flex-col gap-2 text-xs">
      {restore.isError ? (
        <p role="alert" className="text-destructive">
          {t(reasonOf(restore.error, "bots.forgotten.restoreFailed"))}
        </p>
      ) : null}
      {unreadable > 0 ? (
        <p role="status" className="text-muted-foreground">
          {t("bots.forgotten.unreadable", { n: unreadable })}
        </p>
      ) : null}
      {notes.length === 0 ? (
        backups > 0 && unreadable === backups ? null : (
          <p className="text-muted-foreground">
            {t(backups === 0 ? "bots.forgotten.noBackup" : "bots.forgotten.empty")}
          </p>
        )
      ) : (
        <ul className="divide-y divide-[var(--line)]" data-testid="bot-forgotten-list">
          {notes.map((note) => {
            const hint = STATUS_HINT[note.status];
            return (
              <li key={note.noteId} className="flex items-start gap-2 py-2">
                <div className="min-w-0 flex-1">
                  <p className="break-words font-medium text-foreground">{note.titlePreview}</p>
                  <p className="mt-0.5 break-words text-muted-foreground">{note.bodyPreview}</p>
                  <p className="mt-0.5 text-muted-foreground">
                    {t("bots.forgotten.when", {
                      date: new Date(note.forgottenAt).toLocaleDateString(
                        lang === "ko" ? "ko-KR" : "en-US",
                        { month: "long", day: "numeric" },
                      ),
                    })}
                    {hint ? ` ${t(hint)}` : null}
                  </p>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  aria-label={t("bots.forgotten.restoreNamed", { title: note.titlePreview })}
                  disabled={locked || busy}
                  onClick={() => restore.mutate(note)}
                >
                  {t("bots.forgotten.restore")}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
