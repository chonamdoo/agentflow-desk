import {
  type Attachment,
  ImageMediaType,
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENTS_PER_MESSAGE,
  MAX_TOTAL_ATTACHMENT_BYTES,
} from "@codeden/contracts";
import { FileArchive, FileText, Film, Music, X } from "lucide-react";
import { useId } from "react";
import type { ComposerAttachment } from "@/stores/composer";

let n = 0;
const nextId = () => `att-${Date.now().toString(36)}-${n++}`;

/**
 * Composer attachments as message input: images and uploaded files inline as base64, and
 * workspace mentions carry only a path. A file upload's `path` starts as its name; the server
 * stores the bytes and gives the agent the stored file's path.
 */
export function toInputAttachments(attachments: ComposerAttachment[]): Attachment[] {
  return attachments.map((a) =>
    a.type === "image"
      ? {
          type: "image",
          mediaType: a.mediaType,
          name: a.name,
          source: { type: "base64", data: a.data },
        }
      : {
          type: "file",
          path: a.path,
          name: a.name,
          ...(a.mediaType ? { mediaType: a.mediaType } : {}),
          ...(a.data !== undefined ? { source: { type: "base64", data: a.data } } : {}),
        },
  );
}

/** A file's contents as a `data:` URL. */
function readDataUrl(file: File): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.onabort = () => reject(new Error("File read canceled"));
    reader.readAsDataURL(file);
  });
}

/** The base64 part of a `data:` URL. */
const base64Of = (dataUrl: string) => dataUrl.slice(dataUrl.indexOf(",") + 1);

const VIDEO_MIME_BY_EXT: Readonly<Record<string, string>> = {
  mp4: "video/mp4",
  mov: "video/quicktime",
  webm: "video/webm",
};

const AUDIO_MIME_BY_EXT: Readonly<Record<string, string>> = {
  mp3: "audio/mpeg",
  wav: "audio/wav",
  m4a: "audio/mp4",
  ogg: "audio/ogg",
  flac: "audio/flac",
  aac: "audio/aac",
};

const FALLBACK_MIME_BY_EXT: Readonly<Record<string, string>> = {
  ...VIDEO_MIME_BY_EXT,
  ...AUDIO_MIME_BY_EXT,
  heic: "image/heic",
  heif: "image/heif",
  tif: "image/tiff",
  tiff: "image/tiff",
  bmp: "image/bmp",
  svg: "image/svg+xml",
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  pptx: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  rtf: "application/rtf",
  zip: "application/zip",
  rs: "text/x-rust",
  ts: "text/typescript",
  tsx: "text/typescript",
  js: "text/javascript",
  jsx: "text/javascript",
  mjs: "text/javascript",
  cjs: "text/javascript",
  py: "text/x-python",
  go: "text/x-go",
  java: "text/x-java",
  kt: "text/x-kotlin",
  kts: "text/x-kotlin",
  swift: "text/x-swift",
  c: "text/x-c",
  cc: "text/x-c",
  cpp: "text/x-c",
  h: "text/x-c",
  hpp: "text/x-c",
  cs: "text/x-csharp",
  rb: "text/x-ruby",
  php: "text/x-php",
  sh: "text/x-shellscript",
  zsh: "text/x-shellscript",
  bash: "text/x-shellscript",
  sql: "text/x-sql",
  toml: "application/toml",
  yaml: "application/yaml",
  yml: "application/yaml",
  xml: "application/xml",
  html: "text/html",
  css: "text/css",
  diff: "text/x-diff",
  patch: "text/x-diff",
  jsonl: "application/x-ndjson",
  tsv: "text/tab-separated-values",
  log: "text/plain",
  ini: "text/plain",
  proto: "text/plain",
  graphql: "text/plain",
  gradle: "text/plain",
  dockerfile: "text/plain",
};

const VIDEO_MEDIA_TYPES = new Set(Object.values(VIDEO_MIME_BY_EXT));
const AUDIO_MEDIA_TYPES = new Set(Object.values(AUDIO_MIME_BY_EXT));

function fileExtension(name: string): string | undefined {
  const dot = name.lastIndexOf(".");
  if (dot < 0 || dot === name.length - 1) return undefined;
  return name.slice(dot + 1).toLowerCase();
}

function resolveAttachmentMediaType(file: File): string | undefined {
  const ext = fileExtension(file.name);
  const raw = file.type.trim().toLowerCase();
  if (ext === "ts" && (raw === "" || raw === "video/mp2t" || raw === "application/octet-stream")) {
    return "text/typescript";
  }
  if (raw && raw !== "application/octet-stream") return raw;
  return (ext ? FALLBACK_MIME_BY_EXT[ext] : undefined) ?? (raw || undefined);
}

function attachmentIconKind(
  attachment: ComposerAttachment,
): "video" | "audio" | "archive" | "file" {
  if (attachment.type !== "file") return "file";
  const mediaType = attachment.mediaType?.trim().toLowerCase();
  const ext = fileExtension(attachment.name);
  if ((mediaType && VIDEO_MEDIA_TYPES.has(mediaType)) || (ext && ext in VIDEO_MIME_BY_EXT)) {
    return "video";
  }
  if ((mediaType && AUDIO_MEDIA_TYPES.has(mediaType)) || (ext && ext in AUDIO_MIME_BY_EXT)) {
    return "audio";
  }
  if (mediaType === "application/zip" || ext === "zip") {
    return "archive";
  }
  return "file";
}

function base64DecodedBytes(data: string): number {
  const trimmed = data.trim();
  if (trimmed.length === 0) return 0;
  const padding = trimmed.endsWith("==") ? 2 : trimmed.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor((trimmed.length * 3) / 4) - padding);
}

export const MAX_ATTACHMENT_MB = Math.round(MAX_ATTACHMENT_BYTES / (1024 * 1024));
export const MAX_TOTAL_ATTACHMENT_MB = Math.round(MAX_TOTAL_ATTACHMENT_BYTES / (1024 * 1024));

export type AttachmentIssueCode =
  | "max_count"
  | "empty_file"
  | "too_large"
  | "total_too_large"
  | "read_failed";

export interface AttachmentIssue {
  readonly code: AttachmentIssueCode;
  readonly message: string;
}

export async function filesToAttachments(
  files: File[],
  existing: readonly ComposerAttachment[] = [],
): Promise<{
  attachments: ComposerAttachment[];
  tooLarge: string[];
  errors: string[];
  issues: AttachmentIssue[];
}> {
  const attachments: ComposerAttachment[] = [];
  const tooLarge: string[] = [];
  const errors: string[] = [];
  const issues: AttachmentIssue[] = [];
  const pushIssue = (code: AttachmentIssueCode, message: string) => {
    issues.push({ code, message });
    errors.push(message);
  };
  let acceptedCount = existing.length;
  let totalBytes = existing.reduce(
    (sum, item) => sum + (item.data ? base64DecodedBytes(item.data) : 0),
    0,
  );
  let countLimitReported = false;
  for (const file of files) {
    const name = file.name || "attachment";
    if (acceptedCount >= MAX_ATTACHMENTS_PER_MESSAGE) {
      if (!countLimitReported) {
        pushIssue(
          "max_count",
          `첨부 파일은 최대 ${MAX_ATTACHMENTS_PER_MESSAGE}개까지 추가할 수 있습니다.`,
        );
        countLimitReported = true;
      }
      continue;
    }
    if (file.size === 0) {
      pushIssue("empty_file", `${name}: 빈 파일(0바이트)은 첨부할 수 없습니다.`);
      continue;
    }
    if (file.size > MAX_ATTACHMENT_BYTES) {
      tooLarge.push(file.name || "붙여넣은 파일");
      pushIssue("too_large", `${name} 파일이 ${MAX_ATTACHMENT_MB} MB 제한을 초과했습니다.`);
      continue;
    }
    if (totalBytes + file.size > MAX_TOTAL_ATTACHMENT_BYTES) {
      pushIssue(
        "total_too_large",
        `${name}: 전체 첨부 파일 크기는 ${MAX_TOTAL_ATTACHMENT_MB} MB를 넘을 수 없습니다.`,
      );
      continue;
    }
    let dataUrl: string;
    try {
      dataUrl = await readDataUrl(file);
    } catch {
      pushIssue("read_failed", `${name} 파일을 읽을 수 없습니다.`);
      continue;
    }
    const data = base64Of(dataUrl);
    const resolvedMediaType = resolveAttachmentMediaType(file);
    const media = ImageMediaType.safeParse(resolvedMediaType);
    if (media.success) {
      attachments.push({
        id: nextId(),
        type: "image",
        name: file.name || "pasted-image.png",
        mediaType: media.data,
        data,
        previewUrl: dataUrl,
      });
    } else {
      attachments.push({
        id: nextId(),
        type: "file",
        name,
        path: name,
        data,
        ...(resolvedMediaType ? { mediaType: resolvedMediaType } : {}),
      });
    }
    acceptedCount += 1;
    totalBytes += file.size;
  }
  return { attachments, tooLarge, errors, issues };
}

/** Thumbnails and file chips above the composer text. */
export function AttachmentStrip({
  namedChips = false,
  compact = false,
  items,
  onRemove,
}: {
  namedChips?: boolean;
  compact?: boolean;
  items: ComposerAttachment[];
  onRemove: (id: string) => void;
}) {
  const previewGroup = useId();
  if (items.length === 0) return null;
  if (namedChips) {
    return (
      <div className="composer-files">
        {items.map((a) => {
          const file = (
            <>
              <svg aria-hidden="true" viewBox="0 0 24 24">
                <path d="M6 3h8l5 5v13H6zM14 3v6h5" />
              </svg>
              <span title={a.name}>{a.name}</span>
            </>
          );
          return (
            <div key={a.id} className="composer-file">
              {a.type === "image" ? (
                <details name={previewGroup}>
                  <summary>{file}</summary>
                  <img src={a.previewUrl} alt={a.name} />
                </details>
              ) : (
                file
              )}
              <button type="button" aria-label={`Remove ${a.name}`} onClick={() => onRemove(a.id)}>
                <svg aria-hidden="true" viewBox="0 0 24 24">
                  <path d="M6 6l12 12M6 18 18 6" />
                </svg>
              </button>
            </div>
          );
        })}
      </div>
    );
  }
  return (
    <div className={compact ? "flex min-w-0 flex-wrap gap-2" : "flex flex-wrap gap-2 px-3 pt-3"}>
      {items.map((a) => (
        <div key={a.id} className="group relative animate-rise">
          {a.type === "image" ? (
            <img
              src={a.previewUrl}
              alt={a.name}
              className="size-14 rounded-lg border border-border object-cover"
            />
          ) : (
            <div
              className={`flex max-w-44 items-center gap-2 rounded-lg border border-border bg-muted/40 px-2.5 ${compact ? "h-9 pr-[var(--s7u)]" : "h-14"}`}
            >
              {attachmentIconKind(a) === "video" ? (
                <Film className="size-4 shrink-0 text-muted-foreground" />
              ) : attachmentIconKind(a) === "audio" ? (
                <Music className="size-4 shrink-0 text-muted-foreground" />
              ) : attachmentIconKind(a) === "archive" ? (
                <FileArchive className="size-4 shrink-0 text-muted-foreground" />
              ) : (
                <FileText className="size-4 shrink-0 text-muted-foreground" />
              )}
              <span className="truncate font-mono text-2xs">{a.name}</span>
            </div>
          )}
          <button
            type="button"
            aria-label={`Remove ${a.name}`}
            onClick={() => onRemove(a.id)}
            className={
              compact && a.type !== "image"
                ? "absolute inset-y-0 right-0 flex w-7 items-center justify-center rounded-lg text-muted-foreground hover:text-foreground"
                : "absolute -top-1.5 -right-1.5 flex size-5 items-center justify-center rounded-full border border-border bg-popover text-muted-foreground opacity-0 shadow-sm transition-opacity group-hover:opacity-100 focus-visible:opacity-100 hover:text-foreground touch:opacity-100"
            }
          >
            <X className="size-3" />
          </button>
        </div>
      ))}
    </div>
  );
}
