import type { Attachment, QueuedMessage, Session } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FileText, ListOrdered, Pencil, SendHorizontal, Trash2 } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { ImageGallery, ImageThumbnail } from "@/components/common/image-viewer";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { attachmentGallery } from "@/lib/attachments";
import { ageShort } from "@/lib/format";
import { t as translateCurrent, useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { useProjectArchived } from "@/lib/queries";
import { queueKey, queuePosition, senderLabel, useQueuedMessages } from "@/lib/queue";
import { matchesCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useWriteBlockedReason } from "@/lib/view-only";

const LONG_WAIT_MS = 10 * 60_000;

function attachmentName(attachment: Attachment): string {
  if (attachment.type === "file") return attachment.name ?? attachment.path;
  if (attachment.source.type === "path") return attachment.name ?? attachment.source.path;
  return attachment.name ?? translateCurrent("thread.queue.image");
}

/** An image opens in the viewer (`image` is its place in the gallery); a file shows its name. */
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

function QueuedRow({
  session,
  message,
  index,
  running,
  canSendNow,
  blockedReason,
}: {
  session: Session;
  message: QueuedMessage;
  index: number;
  running: boolean;
  canSendNow: boolean;
  blockedReason: string | null;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState<string | null>(null);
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
    onSuccess: () => void refresh(),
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
  const canEdit = message.editable !== false;
  const from = senderLabel(message.from);
  const save = () => {
    if (!canEdit || draft === null || busy || blocked || actionInFlightRef.current) return;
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
    if (busy || blocked || actionInFlightRef.current) return;
    if (isClientDisconnected()) {
      toast.error(offlineActionErrorMessage());
      return;
    }
    actionInFlightRef.current = true;
    sendNow.mutate();
  };
  const handleRemove = () => {
    if (busy || blocked || actionInFlightRef.current) return;
    if (isClientDisconnected()) {
      toast.error(offlineActionErrorMessage());
      return;
    }
    actionInFlightRef.current = true;
    remove.mutate();
  };

  return (
    <li
      className="group flex items-start gap-2.5 px-3 py-2"
      data-testid="queued-message"
      aria-label={t("thread.queue.rowLabel", { pos: queuePosition(index) })}
    >
      <span className="mt-0.5 w-9 shrink-0 text-3xs font-medium text-muted-foreground uppercase">
        {queuePosition(index)}
      </span>
      <div className="min-w-0 flex-1 space-y-1">
        {from && <div className="text-3xs font-medium text-primary/80">{from}</div>}
        {draft === null ? (
          message.input.text && (
            <p className="line-clamp-3 text-xs leading-relaxed whitespace-pre-wrap text-foreground">
              {message.input.text}
            </p>
          )
        ) : (
          <div className="space-y-1.5">
            <Textarea
              autoFocus
              aria-label={t("thread.queue.editLabel")}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setDraft(null);
                if (matchesCombo(e.nativeEvent, "mod+enter")) {
                  e.preventDefault();
                  if (!e.repeat) save();
                }
              }}
              className="min-h-16 text-xs"
            />
            <div className="flex gap-1.5">
              <Button size="xs" onClick={save} disabled={busy || blocked}>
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
            <div className="flex flex-wrap gap-1">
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
      {draft === null && (
        <div className="flex shrink-0 items-center gap-0.5 opacity-70 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
          {canSendNow && (
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={t("thread.queue.sendNow")}
              title={
                blockedReason ?? t(running ? "thread.queue.sendNowStops" : "thread.queue.sendNow")
              }
              disabled={busy || blocked}
              onClick={handleSendNow}
            >
              <SendHorizontal />
            </Button>
          )}
          {canEdit && (
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={t("common.edit")}
              title={blockedReason ?? t("common.edit")}
              disabled={busy || blocked}
              onClick={() => {
                if (blocked) return;
                setDraft(message.input.text);
              }}
            >
              <Pencil />
            </Button>
          )}
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label={t("common.delete")}
            title={blockedReason ?? t("common.delete")}
            disabled={busy || blocked}
            onClick={handleRemove}
          >
            <Trash2 />
          </Button>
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
  blockedReason,
}: {
  session: Session;
  messages: readonly QueuedMessage[];
  running: boolean;
  canSendNow: boolean;
  blockedReason: string | null;
}) {
  const { lang, t } = useI18n();
  const now = useNow();
  const next = messages[0]?.createdAt;
  const waited = next ? now - Date.parse(next) : 0;
  const preview = messages
    .slice(0, 2)
    .map((m) => m.input.text.trim())
    .filter(Boolean)
    .join(" · ");
  const hint =
    canSendNow && blockedReason === null
      ? t(running ? "thread.queue.waitsForTurn" : "thread.queue.waitsForYou")
      : "";
  const note = preview || hint;
  const waitText = next ? t("thread.queue.nextWaiting", { ago: ageShort(next, lang, now) }) : "";
  const waitTitle = next
    ? t("thread.queue.nextWaitTitle", { time: new Date(next).toLocaleString() })
    : "";
  return (
    <section
      aria-label={t("thread.queue.label")}
      data-testid="queued-messages"
      className="mx-auto w-full max-w-[46rem] px-3 pb-2 sm:px-6"
    >
      <div className="overflow-hidden rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))] animate-rise">
        <div className="flex items-center gap-2 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))]/55 px-3 py-1.5 text-3xs text-[var(--fg3,var(--muted-foreground))]">
          <ListOrdered className="size-3 shrink-0" />
          <span className="shrink-0 font-medium text-[var(--fg,var(--foreground))]">
            {t("thread.queue.count", { count: messages.length })}
          </span>
          <span className="min-w-0 flex-1 truncate">{note && `· ${note}`}</span>
          {next && waited >= 60_000 && (
            <span
              className={cn(
                "shrink-0 tabular-nums",
                waited >= LONG_WAIT_MS && "font-medium text-status-waiting",
              )}
              title={waitTitle}
            >
              {waitText}
            </span>
          )}
        </div>
        {blockedReason && (
          <p
            role="status"
            className="border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))]/35 px-3 py-1.5 text-2xs text-[var(--fg3,var(--muted-foreground))]"
          >
            {blockedReason}
          </p>
        )}
        <ul className="max-h-64 divide-y divide-[var(--line,var(--border))] overflow-y-auto scroll-thin">
          {messages.map((m, i) => (
            <QueuedRow
              key={m.id}
              session={session}
              message={m}
              index={i}
              running={running}
              canSendNow={canSendNow}
              blockedReason={blockedReason}
            />
          ))}
        </ul>
      </div>
    </section>
  );
}

export function QueuedMessages({ session, running }: { session: Session; running: boolean }) {
  const { t } = useI18n();
  const { data: messages = [] } = useQueuedMessages(session.id);
  const projectArchived = useProjectArchived(session.projectId);
  const writeBlockedReason = useWriteBlockedReason();
  const sessionArchived = Boolean(session.archivedAt);
  const readOnly = projectArchived || sessionArchived;
  const blockedReason = projectArchived
    ? t("composer.archivedProjectReadonly")
    : sessionArchived
      ? t("composer.archivedSessionReadonly")
      : writeBlockedReason;
  if (messages.length === 0) return null;
  return (
    <QueuedMessagesTray
      session={session}
      messages={messages}
      running={running}
      canSendNow={running || !readOnly}
      blockedReason={blockedReason}
    />
  );
}
