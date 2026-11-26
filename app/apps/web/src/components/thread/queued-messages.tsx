import type { Attachment, QueuedMessage, Session } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FileText, ListOrdered, Pencil, SendHorizontal, Square, Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { toast } from "sonner";
import { ImageGallery, ImageThumbnail } from "@/components/common/image-viewer";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { attachmentGallery } from "@/lib/attachments";
import { ageShort } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { queueKey, queuePosition, senderLabel, useQueuedMessages } from "@/lib/queue";
import { cn } from "@/lib/utils";

const LONG_WAIT_MS = 10 * 60_000;

function attachmentName(attachment: Attachment): string {
  if (attachment.type === "file") return attachment.name ?? attachment.path;
  if (attachment.source.type === "path") return attachment.name ?? attachment.source.path;
  return attachment.name ?? "image";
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
  if (image >= 0 && src) {
    return (
      <ImageThumbnail index={image} className="rounded-md">
        <img
          src={src}
          alt={attachment.name ?? "Attached image"}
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
  canSteer,
}: {
  session: Session;
  message: QueuedMessage;
  index: number;
  canSteer: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState<string | null>(null);
  const refresh = () => queryClient.invalidateQueries({ queryKey: queueKey(session.id) });
  // A 409 means delivery took the message first: say so and let the list catch up.
  const onError = (e: Error) => {
    toast.error(e.message || "Couldn't change the queued message");
    void refresh();
  };
  const edit = useMutation({
    mutationFn: (text: string) => client.queue.edit(session.id, message.id, text),
    onSuccess: () => {
      setDraft(null);
      void refresh();
    },
    onError,
  });
  const remove = useMutation({
    mutationFn: () => client.queue.remove(session.id, message.id),
    onSuccess: () => void refresh(),
    onError,
  });
  const sendNow = useMutation({
    mutationFn: () => client.queue.sendNow(session.id, message.id),
    onSuccess: () => {
      toast("Sent to the running turn");
      void refresh();
    },
    onError,
  });
  const gallery = useMemo(
    () => attachmentGallery(message.input.attachments, client.artifactUrl),
    [message.input.attachments, client],
  );
  const busy = edit.isPending || remove.isPending || sendNow.isPending;
  const from = senderLabel(message.from);
  const save = () => {
    if (draft === null) return;
    if (draft.trim() === message.input.text.trim()) setDraft(null);
    else edit.mutate(draft.trim());
  };

  return (
    <li
      className="group flex items-start gap-2.5 px-3 py-2"
      data-testid="queued-message"
      aria-label={`${queuePosition(index)} queued message`}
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
              aria-label="Edit queued message"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setDraft(null);
                if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) save();
              }}
              className="min-h-16 text-xs"
            />
            <div className="flex gap-1.5">
              <Button size="xs" onClick={save} disabled={busy}>
                Save
              </Button>
              <Button size="xs" variant="ghost" onClick={() => setDraft(null)}>
                Cancel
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
          {canSteer && (
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label="Send now"
              title="Send now, into the running turn"
              disabled={busy}
              onClick={() => sendNow.mutate()}
            >
              <SendHorizontal />
            </Button>
          )}
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label="Edit"
            title="Edit"
            disabled={busy}
            onClick={() => setDraft(message.input.text)}
          >
            <Pencil />
          </Button>
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label="Delete"
            title="Delete"
            disabled={busy}
            onClick={() => remove.mutate()}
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
  running,
  messages,
  canSteer,
  stopPending,
  onStop,
}: {
  session: Session;
  running: boolean;
  messages: readonly QueuedMessage[];
  canSteer: boolean;
  stopPending: boolean;
  onStop: () => void;
}) {
  const { lang } = useI18n();
  const now = useNow();
  const next = messages[0]?.createdAt;
  const waited = next ? now - Date.parse(next) : 0;
  const preview = messages
    .slice(0, 2)
    .map((m) => m.input.text.trim())
    .filter(Boolean)
    .join(" · ");
  const waitText = next
    ? lang === "ko"
      ? `다음 대기 ${ageShort(next, now)}`
      : `next waiting ${ageShort(next, now)}`
    : "";
  const waitTitle = next
    ? lang === "ko"
      ? `다음 메시지가 대기열에 들어간 시각: ${new Date(next).toLocaleString()}`
      : `The next message was queued ${new Date(next).toLocaleString()}`
    : "";
  return (
    <section
      aria-label="Queued messages"
      data-testid="queued-messages"
      className="mx-auto w-full max-w-[46rem] px-3 pb-2 sm:px-6"
    >
      <div className="overflow-hidden rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))] animate-rise">
        <div className="flex items-center gap-2 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))]/55 px-3 py-1.5 text-3xs text-[var(--fg3,var(--muted-foreground))]">
          <ListOrdered className="size-3 shrink-0" />
          <span className="shrink-0 font-medium text-[var(--fg,var(--foreground))]">
            {messages.length} queued
          </span>
          <span className="min-w-0 flex-1 truncate">
            {preview ? `· ${preview}` : "· sent one at a time when the current turn ends"}
          </span>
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
          {running && (
            <Button
              size="xs"
              variant="ghost"
              disabled={stopPending}
              onClick={onStop}
              className="h-5 shrink-0 gap-1 px-2 text-3xs text-[var(--failed,var(--destructive))] hover:bg-[color-mix(in_oklch,var(--failed,var(--destructive))_12%,transparent)] hover:text-[var(--failed,var(--destructive))]"
              title="Stop current turn"
            >
              <Square className="size-2 fill-current" /> Stop
            </Button>
          )}
        </div>
        <ul className="max-h-64 divide-y divide-[var(--line,var(--border))] overflow-y-auto scroll-thin">
          {messages.map((m, i) => (
            <QueuedRow key={m.id} session={session} message={m} index={i} canSteer={canSteer} />
          ))}
        </ul>
      </div>
    </section>
  );
}

/**
 * Messages waiting for the running turn to end, just above the composer: each with its
 * position, sender, text and thumbnails, and edit, delete and send-now actions. Send-now
 * steers the running turn, so it shows only while a turn runs on a provider that can steer.
 * A delivered message leaves the tray and shows in the transcript.
 */
export function QueuedMessages({ session, running }: { session: Session; running: boolean }) {
  const client = useClient();
  const { data: messages = [] } = useQueuedMessages(session.id);
  const providerCanSteer = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider)?.capabilities.steer ?? false,
    false,
  );
  const stop = useMutation({
    mutationFn: () => client.interrupt(session.id),
    onSuccess: () => toast("Turn stopped"),
  });
  const canSteer = running && providerCanSteer;
  if (messages.length === 0) return null;
  return (
    <QueuedMessagesTray
      session={session}
      running={running}
      messages={messages}
      canSteer={canSteer}
      stopPending={stop.isPending}
      onStop={() => stop.mutate()}
    />
  );
}
