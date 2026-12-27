import type { Attachment, Session } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, FileText, Pencil } from "lucide-react";
import { useId, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { ImageGallery, ImageThumbnail } from "@/components/common/image-viewer";
import { useBotsStatus } from "@/components/shell/bots-status";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { isHeld, type WaitingMessage } from "@/lib/api/queue-api";
import { attachmentGallery } from "@/lib/attachments";
import { t as translateCurrent, useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "@/lib/offline-guard";
import { useProjectArchived } from "@/lib/queries";
import { queueKey, queuePosition, senderLabel, useQueuedMessages } from "@/lib/queue";
import { matchesCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useWriteBlockedReason } from "@/lib/view-only";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

function attachmentName(attachment: Attachment): string {
  if (attachment.type === "file") return attachment.name ?? attachment.path;
  if (attachment.source.type === "path") return attachment.name ?? attachment.source.path;
  return attachment.name ?? translateCurrent("thread.queue.image");
}

function Thumbnail({
  attachment,
  image,
  src,
}: {
  attachment: Attachment;
  image: number;
  src: string | undefined;
}) {
  const { t } = useI18n();
  if (image >= 0 && src) {
    return (
      <ImageThumbnail index={image} className="rounded-md">
        <img
          src={src}
          alt={attachment.name ?? t("thread.queue.attachedImage")}
          className="block size-8 rounded-md border border-border object-cover"
        />
      </ImageThumbnail>
    );
  }
  const name = attachmentName(attachment);
  return (
    <span className="inline-flex h-8 max-w-40 items-center gap-1 rounded-md border border-border px-1.5 font-mono text-3xs text-muted-foreground">
      <FileText className="size-3 shrink-0" />
      <span className="truncate">{name}</span>
    </span>
  );
}

function restoreToComposer(sessionId: string, text: string) {
  const trimmed = text.trim();
  if (!trimmed) return;
  const store = useComposerStore.getState();
  const current = getDraft(store, sessionId).text.trim();
  const next = current ? `${trimmed}\n\n${current}` : trimmed;
  store.setText(sessionId, next);
  store.focus();
}

function QueuedRow({
  session,
  message,
  index,
  running,
  canSendNow,
  offline,
  blockedReason,
  warningId,
  behindHeld,
  ownerViewer,
  primary = false,
}: {
  session: Session;
  message: WaitingMessage;
  index: number;
  running: boolean;
  canSendNow: boolean;
  offline: boolean;
  blockedReason: string | null;
  warningId?: string;
  behindHeld: boolean;
  ownerViewer: boolean;
  primary?: boolean;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState<string | null>(null);
  const [afterTurn, setAfterTurn] = useState(true);
  const actionInFlightRef = useRef(false);
  const blocked = blockedReason !== null;
  const refresh = () => queryClient.invalidateQueries({ queryKey: queueKey(session.id) });
  const onError = (e: Error) => {
    toast.error(e.message || t("thread.queue.changeFailed"));
    void refresh();
  };
  const edit = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (text: string) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError());
      }
      return client.queue.edit(session.id, message.id, text);
    },
    onSuccess: () => {
      setDraft(null);
      void refresh();
    },
    onError,
    onSettled: () => {
      actionInFlightRef.current = false;
    },
  });
  const remove = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: () => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError());
      }
      return client.queue.remove(session.id, message.id);
    },
    onSuccess: () => {
      const hasText = Boolean(message.input.text.trim());
      const hasAttachments = message.input.attachments.length > 0;
      if (!isHeld(message) && message.from === "user" && hasText) {
        restoreToComposer(session.id, message.input.text);
        toast.info(
          t(
            hasAttachments
              ? "thread.queue.restoredWithLostAttachments"
              : "thread.queue.restoredToComposer",
          ),
        );
      } else {
        toast.info(t("thread.queue.canceled"));
      }
      void refresh();
    },
    onError,
    onSettled: () => {
      actionInFlightRef.current = false;
    },
  });
  const sendNow = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: () => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError());
      }
      return client.queue.sendNow(session.id, message.id);
    },
    onSuccess: () => {
      toast(t("thread.queue.sentNow"));
      void refresh();
    },
    onError,
    onSettled: () => {
      actionInFlightRef.current = false;
    },
  });
  const gallery = useMemo(
    () => attachmentGallery(message.input.attachments, client.artifactUrl),
    [message.input.attachments, client],
  );
  const busy = edit.isPending || remove.isPending || sendNow.isPending;
  const locked = busy || blocked || offline;
  const held = isHeld(message);
  const ownerOnly = held && !ownerViewer;
  const sendNowShown = canSendNow && !ownerOnly && (ownerViewer || !behindHeld);
  const cancelLocked = locked && !(held && Boolean(session.archivedAt) && !busy && !offline);
  const canEdit = message.editable !== false && ownerViewer;
  const holdStatus = held
    ? [
        message.deviceName
          ? t("thread.queue.heldFrom", { device: message.deviceName })
          : t("thread.queue.held"),
        ownerOnly ? t("thread.queue.heldOwnerOnly") : null,
      ]
        .filter(Boolean)
        .join(" ")
    : behindHeld
      ? t("thread.queue.behindHeld")
      : null;
  const from = senderLabel(message.from);
  const save = () => {
    if (!canEdit || draft === null || locked || actionInFlightRef.current) return;
    if (draft.trim() === message.input.text.trim()) {
      setDraft(null);
      return;
    }
    if (isClientDisconnected()) {
      toast.error(offlineActionErrorMessage());
      return;
    }
    actionInFlightRef.current = true;
    edit.mutate(draft.trim());
  };
  const handleSendNow = () => {
    if (locked || actionInFlightRef.current) return;
    if (isClientDisconnected()) {
      toast.error(offlineActionErrorMessage());
      return;
    }
    actionInFlightRef.current = true;
    sendNow.mutate();
  };
  const handleRemove = () => {
    if (cancelLocked || actionInFlightRef.current) return;
    if (isClientDisconnected()) {
      toast.error(offlineActionErrorMessage());
      return;
    }
    actionInFlightRef.current = true;
    remove.mutate();
  };

  return (
    <li
      data-part="msg"
      data-testid="queued-message"
      data-queued-primary={primary ? "true" : undefined}
      data-held={held ? "true" : undefined}
      aria-label={t("thread.queue.rowLabel", { pos: queuePosition(index) })}
      className={cn(
        "flex flex-col gap-1.5 rounded-[var(--r-lg)] px-3 py-2.5",
        primary ? "bg-[var(--card)] shadow-[var(--lift-1)]" : "bg-[var(--hov)]",
      )}
    >
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1 space-y-1">
          {from && (
            <div className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">{from}</div>
          )}
          {draft === null ? (
            message.input.text && (
              <div className="ml-auto max-w-full rounded-[var(--r-lg)] bg-[var(--s2)] px-3 py-2 opacity-80">
                <p className="line-clamp-2 text-[length:var(--t-body)] leading-relaxed whitespace-pre-wrap text-[var(--fg2)]">
                  {message.input.text}
                </p>
              </div>
            )
          ) : (
            <div className="space-y-1.5">
              <Textarea
                autoFocus
                aria-label={t("thread.queue.editLabel")}
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposingEvent(e)) return;
                  if (e.key === "Escape") setDraft(null);
                  if (matchesCombo(e.nativeEvent, "mod+enter")) {
                    e.preventDefault();
                    if (!e.repeat) save();
                  }
                }}
                className="min-h-16 text-xs"
              />
              <div className="flex gap-1.5">
                <Button
                  size="xs"
                  onClick={save}
                  disabled={locked}
                  title={blockedReason ?? undefined}
                >
                  {t("common.save")}
                </Button>
                <Button size="xs" variant="ghost" onClick={() => setDraft(null)}>
                  {t("ambient.cancel")}
                </Button>
              </div>
            </div>
          )}
          {message.input.attachments.length > 0 && (
            <ImageGallery images={gallery.images}>
              <div className="flex flex-wrap gap-1 pt-0.5">
                {(() => {
                  const seen = new Map<string, number>();
                  return message.input.attachments.map((a, pos) => {
                    const base = `${a.type}:${attachmentName(a)}`;
                    const count = (seen.get(base) ?? 0) + 1;
                    seen.set(base, count);
                    const image = gallery.positions[pos] ?? -1;
                    return (
                      <Thumbnail
                        key={`${base}#${count}`}
                        attachment={a}
                        image={image}
                        src={gallery.images[image]?.src}
                      />
                    );
                  });
                })()}
              </div>
            </ImageGallery>
          )}
        </div>
        {draft === null && canEdit && (
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label={t("common.edit")}
            title={blockedReason ?? t("common.edit")}
            disabled={locked}
            onClick={() => setDraft(message.input.text)}
            className="shrink-0 text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-[var(--sz-control-lg)]"
          >
            <Pencil />
          </Button>
        )}
      </div>

      {draft === null && (
        <div className="flex flex-wrap items-center justify-end gap-1.5 text-[length:var(--t-2xs)]">
          <span
            role="status"
            data-testid="queued-status"
            className={cn(
              "min-w-0 break-words",
              holdStatus ? "w-full" : "mr-auto",
              held ? "font-medium text-[var(--needs)]" : "text-[var(--fg3)]",
            )}
          >
            {holdStatus ??
              (afterTurn && running
                ? t("thread.queue.statusAfterTurn")
                : t("thread.queue.statusWaiting"))}
          </span>
          {sendNowShown && (
            <button
              type="button"
              data-testid="queued-send-now-btn"
              aria-describedby={warningId}
              title={
                blockedReason ?? t(running ? "thread.queue.sendNowStops" : "thread.queue.sendNow")
              }
              disabled={locked}
              onClick={handleSendNow}
              className="nara-focus-inset min-h-8 rounded-[var(--r-md)] bg-[var(--s3)] px-2.5 font-medium text-[var(--fg)] hover:bg-[var(--sel)] disabled:opacity-40 max-md:min-h-[var(--sz-control-lg)]"
            >
              {t("thread.queue.sendNow")}
            </button>
          )}
          {!held && !behindHeld && (
            <button
              type="button"
              data-testid="queued-after-turn-btn"
              aria-pressed={afterTurn}
              title={blockedReason ?? undefined}
              disabled={locked}
              onClick={() => setAfterTurn((prev) => !prev)}
              className={cn(
                "nara-focus-inset min-h-8 rounded-[var(--r-md)] px-2.5 font-medium disabled:opacity-40 max-md:min-h-[var(--sz-control-lg)]",
                afterTurn
                  ? "bg-[var(--sel)] text-[var(--fg)]"
                  : "bg-transparent text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
              )}
            >
              {t("thread.queue.afterTurn")}
            </button>
          )}
          {!ownerOnly && (
            <button
              type="button"
              data-testid="queued-cancel-btn"
              title={blockedReason ?? undefined}
              disabled={cancelLocked}
              onClick={handleRemove}
              className="nara-focus-inset min-h-8 rounded-[var(--r-md)] bg-transparent px-2.5 font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40 max-md:min-h-[var(--sz-control-lg)]"
            >
              {t("thread.queue.cancel")}
            </button>
          )}
        </div>
      )}
    </li>
  );
}

function QueuedMessagesTray({
  session,
  messages,
  running,
  canSendNow,
  offline,
  blockedReason,
}: {
  session: Session;
  messages: readonly WaitingMessage[];
  running: boolean;
  canSendNow: boolean;
  offline: boolean;
  blockedReason: string | null;
}) {
  const { t } = useI18n();
  const [earlierToggled, setEarlierToggled] = useState<boolean | null>(null);
  const sendNowWarningId = useId();
  const warningId = running && canSendNow ? sendNowWarningId : undefined;
  const latestIndex = messages.length - 1;
  const latest = messages[latestIndex];
  const earlier = messages.slice(0, latestIndex);
  const earlierOpen = earlierToggled ?? earlier.some(isHeld);
  const firstHeld = messages.findIndex(isHeld);
  const behindHeld = (index: number) => firstHeld >= 0 && index > firstHeld;
  const ownerViewer = !messages.some((m) => isHeld(m) && m.deviceName === undefined);

  return (
    <section
      aria-label={t("thread.queue.label")}
      data-testid="queued-messages"
      data-offline={offline ? "true" : undefined}
      className="mx-auto w-full max-w-[46rem] space-y-1.5 px-3 pb-2 sm:px-6"
    >
      {warningId && (
        <p
          id={warningId}
          data-testid="queued-send-now-warning"
          className="px-1 text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          {t("thread.queue.sendNowWarning")}
        </p>
      )}
      {blockedReason ? (
        <p
          role="status"
          data-testid="queued-blocked-reason"
          className="px-1 text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          {blockedReason}
        </p>
      ) : null}
      {earlier.length > 0 && (
        <div className="space-y-1.5">
          <button
            type="button"
            data-testid="queued-waiting-toggle"
            aria-expanded={earlierOpen}
            onClick={() => setEarlierToggled(!earlierOpen)}
            className="nara-focus-inset flex min-h-8 w-full items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--hov)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:bg-[var(--sel)] hover:text-[var(--fg)] max-md:min-h-[var(--sz-control-lg)]"
          >
            <span className="tabular-nums">
              {t("thread.queue.waitingGroup", { count: earlier.length })}
            </span>
            <ChevronDown
              aria-hidden="true"
              className={cn(
                "size-3.5 shrink-0 text-[var(--fg3)] transition-transform duration-[var(--dur-1)]",
                earlierOpen && "rotate-180",
              )}
            />
          </button>
          {earlierOpen && (
            <ul className="max-h-64 space-y-1.5 overflow-y-auto scroll-thin">
              {earlier.map((m, i) => (
                <QueuedRow
                  key={m.id}
                  session={session}
                  message={m}
                  index={i}
                  running={running}
                  canSendNow={canSendNow}
                  offline={offline}
                  blockedReason={blockedReason}
                  warningId={warningId}
                  behindHeld={behindHeld(i)}
                  ownerViewer={ownerViewer}
                />
              ))}
            </ul>
          )}
        </div>
      )}
      {latest && (
        <ul className="space-y-1.5">
          <QueuedRow
            key={latest.id}
            session={session}
            message={latest}
            index={latestIndex}
            running={running}
            canSendNow={canSendNow}
            offline={offline}
            blockedReason={blockedReason}
            warningId={warningId}
            behindHeld={behindHeld(latestIndex)}
            ownerViewer={ownerViewer}
            primary
          />
        </ul>
      )}
    </section>
  );
}

export function QueuedMessages({
  session,
  running,
  onlyWhenHeld = false,
}: {
  session: Session;
  running: boolean;
  onlyWhenHeld?: boolean;
}) {
  const { t } = useI18n();
  const { data: messages = [] } = useQueuedMessages(session.id);
  const projectArchived = useProjectArchived(session.projectId);
  const offline = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const botsStatus = useBotsStatus(undefined, 15_000);
  const estopActive = botsStatus.data?.estop ?? false;
  const readOnly = projectArchived || Boolean(session.archivedAt);
  const writeBlockedReason = useWriteBlockedReason();
  const blockedReason =
    writeBlockedReason ?? (readOnly ? t("composer.archivedSessionReadonly") : null);
  if (messages.length === 0 || (onlyWhenHeld && !messages.some(isHeld))) return null;
  return (
    <QueuedMessagesTray
      session={session}
      messages={messages}
      running={running}
      canSendNow={running || !readOnly}
      offline={offline || viewOnly || estopActive}
      blockedReason={blockedReason}
    />
  );
}
