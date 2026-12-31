import { type Artifact, type Attachment, type ItemOf, splitSender } from "@codeden/contracts";
import { AlertTriangle, Copy, FileArchive, FileText, Film, Music, RotateCcw } from "lucide-react";
import { useMemo, useState } from "react";
import { ImageGallery, ImageThumbnail } from "@/components/common/image-viewer";
import { NaraInlineReportGroup, NaraMsg } from "@/components/nara";
import { partitionAssistantGenuiBlocks } from "@/components/nara/report-v1";
import { useClient } from "@/lib/api";
import {
  attachmentFallbackLabel,
  attachmentGallery,
  degradedAttachmentPlaceholder,
  sanitizeAttachmentName,
} from "@/lib/attachments";
import { copyWithFeedback } from "@/lib/copy";
import { messageTimestamp } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import { foldDigest } from "@/lib/orchestration";
import { useConnectionStore } from "@/stores/connection";
import { AnswerMenu } from "./answer-menu";
import { AnswerReadAloudInlineControl } from "./answer-read-aloud-menu";
import { DigestDisclosure, WakeLine } from "./digest-fold";
import { Markdown } from "./markdown";
import { SenderMessage } from "./sender-message";
import {
  renderableDecisionEntries,
  SessionDecisionSurfaces,
  stripRenderedA2UiFences,
} from "./session-decision-surface";
import { SessionHtmlArtifactCards } from "./session-html-artifacts";

/** A file (or an image shown by name): long names are cut with an ellipsis, full on hover. */
const VIDEO_CHIP_MEDIA_TYPES = new Set(["video/mp4", "video/quicktime", "video/webm"]);
const AUDIO_CHIP_MEDIA_TYPES = new Set([
  "audio/mpeg",
  "audio/wav",
  "audio/mp4",
  "audio/ogg",
  "audio/flac",
  "audio/aac",
]);

type FileChipKind = "file" | "video" | "audio" | "archive";

function resolveFileChipKind(attachment: Extract<Attachment, { type: "file" }>): FileChipKind {
  const mediaType = attachment.mediaType?.trim().toLowerCase();
  const target = (attachment.name ?? attachment.path).toLowerCase();
  if (
    (mediaType && VIDEO_CHIP_MEDIA_TYPES.has(mediaType)) ||
    target.endsWith(".mp4") ||
    target.endsWith(".mov") ||
    target.endsWith(".webm")
  ) {
    return "video";
  }
  if (
    (mediaType && AUDIO_CHIP_MEDIA_TYPES.has(mediaType)) ||
    target.endsWith(".mp3") ||
    target.endsWith(".wav") ||
    target.endsWith(".m4a") ||
    target.endsWith(".ogg") ||
    target.endsWith(".flac") ||
    target.endsWith(".aac")
  ) {
    return "audio";
  }
  if (mediaType === "application/zip" || target.endsWith(".zip")) {
    return "archive";
  }
  return "file";
}

function FileChip({
  label,
  href,
  kind = "file",
  unavailable = false,
}: {
  label: string;
  href?: string;
  kind?: FileChipKind;
  unavailable?: boolean;
}) {
  const className =
    "inline-flex h-7 max-w-64 items-center gap-1.5 rounded-md border border-border bg-background/60 px-2 font-mono text-2xs text-muted-foreground";
  const content = (
    <>
      {unavailable ? (
        <AlertTriangle className="size-3.5 shrink-0 text-status-failed" />
      ) : kind === "video" ? (
        <Film className="size-3.5 shrink-0" />
      ) : kind === "audio" ? (
        <Music className="size-3.5 shrink-0" />
      ) : kind === "archive" ? (
        <FileArchive className="size-3.5 shrink-0" />
      ) : (
        <FileText className="size-3.5 shrink-0" />
      )}
      <span className="truncate">{label}</span>
    </>
  );
  if (href && !unavailable) {
    return (
      <a
        href={href}
        target="_blank"
        rel="noopener noreferrer"
        title={label}
        className={`${className} transition-colors hover:border-foreground/30 hover:text-foreground`}
      >
        {content}
      </a>
    );
  }
  return (
    <span
      title={label}
      data-attachment-fallback={unavailable ? "true" : undefined}
      className={className}
    >
      {content}
    </span>
  );
}

/**
 * One attachment: an image opens in the viewer (`image` is its place in the message's
 * gallery, `-1` when it can't be shown); anything else is a chip with its name.
 */
function AttachmentView({
  attachment,
  image,
  src,
  fileHref,
}: {
  attachment: Attachment;
  image: number;
  src: string | undefined;
  fileHref: string | undefined;
}) {
  const { lang } = useI18n();
  const socket = useConnectionStore((s) => s.socket);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const disconnected = useClientDisconnected();
  const [failed, setFailed] = useState<{
    src: string;
    period: number;
    wasDisconnected: boolean;
    retry: number;
  } | null>(null);
  const [retry, setRetry] = useState(0);

  if (!attachment || (attachment.type !== "file" && attachment.type !== "image")) {
    return <FileChip label={degradedAttachmentPlaceholder()} unavailable />;
  }
  if (attachment.type === "file") {
    return (
      <FileChip
        label={attachmentFallbackLabel(attachment)}
        href={fileHref}
        kind={resolveFileChipKind(attachment)}
      />
    );
  }
  const fallbackLabel = attachmentFallbackLabel(attachment);
  // Images are served from artifacts; the browser never loads a filesystem path. A path the
  // server could not map to an artifact arrives as a bare file name.
  if (image < 0 || !src) {
    const corruptInline = attachment.source?.type !== "path";
    return (
      <FileChip
        label={corruptInline ? degradedAttachmentPlaceholder(fallbackLabel) : fallbackLabel}
        unavailable={corruptInline}
      />
    );
  }
  const connected = !disconnected && socket === "open";
  const recoveredOnline = Boolean(failed?.wasDisconnected && connected);
  const recoveredSocket = Boolean(failed && failed.period !== connectionPeriod && connected);
  const isFailed =
    failed !== null &&
    failed.src === src &&
    failed.retry === retry &&
    !recoveredOnline &&
    !recoveredSocket;
  if (isFailed) {
    const retryLabel = lang === "ko" ? "다시 불러오기" : "Retry";
    const blockedReason = disconnected ? offlineActionErrorMessage(lang) : undefined;
    return (
      <span
        className="inline-flex flex-wrap items-center gap-1.5"
        data-testid="attachment-load-failed"
      >
        <FileChip label={degradedAttachmentPlaceholder(fallbackLabel)} unavailable />
        <button
          type="button"
          data-testid="attachment-retry-button"
          disabled={disconnected}
          title={blockedReason ?? retryLabel}
          onClick={() => {
            setRetry((n) => n + 1);
            setFailed(null);
          }}
          className="inline-flex h-7 items-center gap-1 rounded-md border border-border bg-background/60 px-2 text-2xs text-muted-foreground transition-colors hover:border-foreground/30 hover:text-foreground disabled:cursor-not-allowed disabled:opacity-50 pointer-coarse:min-h-11"
        >
          <RotateCcw className="size-3 shrink-0" />
          <span>{retryLabel}</span>
        </button>
        {blockedReason && (
          <span role="status" className="text-3xs text-muted-foreground">
            {blockedReason}
          </span>
        )}
      </span>
    );
  }
  return (
    <ImageThumbnail index={image} className="block overflow-hidden rounded-lg border border-border">
      <img
        key={retry}
        src={src}
        alt={sanitizeAttachmentName(attachment.name, "Attached image")}
        className="h-28 w-auto max-w-64 object-cover"
        onLoad={() => setFailed(null)}
        onError={() =>
          setFailed({
            src,
            period: connectionPeriod,
            wasDisconnected: !connected,
            retry,
          })
        }
      />
    </ImageThumbnail>
  );
}

function attachmentKeys(id: string, attachments: readonly Attachment[]): string[] {
  const seen = new Map<string, number>();
  return attachments.map((a) => {
    const src = a?.source;
    const ref = !src
      ? ""
      : src.type === "artifact"
        ? src.artifactId
        : src.type === "path"
          ? src.path
          : `${src.data.length}:${src.data.slice(0, 24)}`;
    const base = `${id}:${a?.type}:${a?.name ?? ""}:${src?.type ?? ""}:${ref}`;
    const count = (seen.get(base) ?? 0) + 1;
    seen.set(base, count);
    return `${base}#${count}`;
  });
}

function Attachments({ id, attachments }: { id: string; attachments: Attachment[] }) {
  const client = useClient();
  const { images, positions } = useMemo(
    () => attachmentGallery(attachments, client.artifactUrl),
    [attachments, client],
  );
  const keys = useMemo(() => attachmentKeys(id, attachments), [id, attachments]);
  return (
    <ImageGallery images={images}>
      <div className="flex max-w-[80%] flex-wrap justify-end gap-1.5">
        {attachments.map((a, i) => {
          const image = positions[i] ?? -1;
          const fileHref =
            a?.type === "file" &&
            a.source?.type === "artifact" &&
            a.source.artifactId.trim().length > 0
              ? client.artifactUrl(a.source.artifactId)
              : undefined;
          return (
            <AttachmentView
              key={keys[i]}
              attachment={a}
              image={image}
              src={images[image]?.src}
              fileHref={fileHref}
            />
          );
        })}
      </div>
    </ImageGallery>
  );
}

export const SIDE_CHAT_HEADER = /^\[From side chat [^\]\n]*\]\r?\n\r?\n/;

/**
 * User message: a soft right-aligned bubble with attachments above the text. The status digest
 * CodeDen adds for role sessions is folded away; automatic wake-ups become a quiet divider.
 * A message from anyone else (a PM, the orchestrator, the factory, an automation, CodeDen),
 * a session's opening brief included, becomes a Markdown card headed by its sender. The user's
 * own text stays plain, exactly as typed.
 */
export function UserMessage({
  item,
  timestamp,
}: {
  item: ItemOf<"user_message">;
  timestamp?: string;
}) {
  const { lang, t } = useI18n();
  const { attachments, from: recorded } = item.input;
  const delivery = item.sideChatDelivery;
  const folded = useMemo(() => foldDigest(item.input.text), [item.input.text]);
  const sender = useMemo(() => splitSender(folded.text, recorded), [folded.text, recorded]);
  if (folded.wake && attachments.length === 0) {
    return <WakeLine folded={folded} timestamp={timestamp} />;
  }
  const from = sender.from === "user" ? null : sender.from;
  const text = delivery ? folded.text.replace(SIDE_CHAT_HEADER, "") : folded.text;
  const formatted = timestamp ? messageTimestamp(timestamp, lang) : "";
  return (
    <div className="group flex min-w-0 max-w-full flex-col items-end gap-1.5 animate-rise">
      <DigestDisclosure folded={folded} />
      {delivery && (
        <p data-testid="side-chat-delivery" className="px-1 text-3xs text-[var(--fg3)] break-words">
          {t("thread.fromSideChat", { title: delivery.title || delivery.sessionId.slice(0, 8) })}
        </p>
      )}
      {attachments.length > 0 && <Attachments id={item.id} attachments={attachments} />}
      {from ? (
        <SenderMessage from={from} text={sender.text} timestamp={timestamp} />
      ) : (
        <>
          {text && (
            <NaraMsg
              sender="user"
              author=""
              state="done"
              content={
                <span className="block min-w-0 max-w-full whitespace-pre-wrap [overflow-wrap:anywhere]">
                  {text}
                </span>
              }
            />
          )}
          {formatted && timestamp && (
            <time
              dateTime={timestamp}
              title={new Date(timestamp).toLocaleString()}
              data-testid="message-timestamp"
              className="px-1 text-3xs text-[var(--fg3)] tabular-nums"
            >
              {formatted}
            </time>
          )}
        </>
      )}
    </div>
  );
}

/** Assistant message: plain markdown, no bubble, with a hover copy action. */
export function AssistantMessage({
  item,
  streaming,
  timestamp,
  sessionId,
  threadId,
  current = false,
  menuTurnId,
  hiddenDecisionBlockIds,
  htmlArtifacts,
}: {
  item: ItemOf<"assistant_message">;
  streaming: boolean;
  timestamp?: string;
  sessionId?: string;
  threadId?: string;
  current?: boolean;
  menuTurnId?: string;
  hiddenDecisionBlockIds?: ReadonlySet<string>;
  htmlArtifacts?: readonly Artifact[];
}) {
  const { lang, t } = useI18n();
  const formatted = timestamp ? messageTimestamp(timestamp, lang) : "";
  const { reportBlocks, decisionBlocks } = useMemo(
    () => partitionAssistantGenuiBlocks(item.genuiBlocks),
    [item.genuiBlocks],
  );
  const rendered = useMemo(
    () => (sessionId ? renderableDecisionEntries(decisionBlocks) : []),
    [sessionId, decisionBlocks],
  );
  const shown = stripRenderedA2UiFences(item.text, rendered);
  return (
    <div
      data-part="msg"
      data-sender="assistant"
      data-state={streaming ? "streaming" : "done"}
      className="group relative min-w-0 max-w-full"
    >
      {reportBlocks.length > 0 && <NaraInlineReportGroup blocks={reportBlocks} />}
      <Markdown streaming={streaming}>{shown}</Markdown>
      {sessionId && rendered.length > 0 && (
        <SessionDecisionSurfaces
          sessionId={sessionId}
          rendered={rendered}
          current={current && !streaming}
          hiddenBlockIds={hiddenDecisionBlockIds}
        />
      )}
      {!streaming && sessionId && htmlArtifacts && htmlArtifacts.length > 0 && (
        <SessionHtmlArtifactCards
          sessionId={sessionId}
          threadId={threadId}
          itemId={item.id}
          artifacts={htmlArtifacts}
        />
      )}
      {!streaming && (item.text || (formatted && timestamp)) && (
        <div className="absolute -bottom-5 left-0 flex items-center gap-2.5 text-3xs text-muted-foreground pointer-coarse:static pointer-coarse:mt-[var(--s1u)]">
          {formatted && timestamp && (
            <time
              dateTime={timestamp}
              title={new Date(timestamp).toLocaleString()}
              data-testid="message-timestamp"
              className="text-muted-foreground/70 tabular-nums"
            >
              {formatted}
            </time>
          )}
          {item.text && (
            <button
              type="button"
              className="flex items-center justify-center gap-1 opacity-0 transition-opacity group-hover:opacity-100 hover:text-foreground touch:opacity-100 pointer-coarse:px-[var(--s2u)]"
              onClick={() => void copyWithFeedback(item.text, t("answer.copied"))}
            >
              <Copy className="size-3" /> {t("setup.copy")}
            </button>
          )}
          {item.text && sessionId && menuTurnId && (
            <AnswerMenu
              sessionId={sessionId}
              turnId={menuTurnId}
              messageId={item.id}
              text={item.text}
              shown={shown}
            />
          )}
        </div>
      )}
      {!streaming && item.text && sessionId && menuTurnId && (
        <AnswerReadAloudInlineControl
          sessionId={sessionId}
          messageId={item.id}
          className="mt-6 pointer-coarse:mt-[var(--s1u)]"
        />
      )}
    </div>
  );
}
