import {
  type Attachment,
  ImageMediaType,
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENTS_PER_MESSAGE,
  MAX_TOTAL_ATTACHMENT_BYTES,
} from "@codeden/contracts";
import { FileArchive, FileText, Film, ImageIcon, Music, X } from "lucide-react";
import { useId, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import type { ComposerAttachment } from "@/stores/composer";
import { imageRankMap, isNumberableImage } from "./composer-document";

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
  let countLimitRejected = 0;
  for (const file of files) {
    const name = file.name || "attachment";
    if (acceptedCount >= MAX_ATTACHMENTS_PER_MESSAGE) {
      countLimitRejected += 1;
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
  if (countLimitRejected > 0) {
    pushIssue(
      "max_count",
      `파일은 ${MAX_ATTACHMENTS_PER_MESSAGE}개까지 붙일 수 있어요. ${countLimitRejected}개는 붙이지 못했어요.`,
    );
  }
  return { attachments, tooLarge, errors, issues };
}

const ATTACHMENT_ICONS = {
  video: Film,
  audio: Music,
  archive: FileArchive,
  file: FileText,
} as const;

/** Thumbnails and file chips above the composer text. */
export function AttachmentStrip({
  items,
  onRemove,
}: {
  items: readonly ComposerAttachment[];
  onRemove: (id: string) => void;
}) {
  const { lang } = useI18n();
  const previewGroup = useId();
  const [failedPreviews, setFailedPreviews] = useState<ReadonlySet<string>>(() => new Set());
  const previewRefs = useRef<Map<string, HTMLElement>>(new Map());
  if (items.length === 0) return null;
  const ranks = imageRankMap(items);
  return (
    <div
      className="composer-files"
      data-testid="composer-attachments"
      data-attachment-count={items.length}
    >
      {items.map((a) => {
        const numberable = isNumberableImage(a);
        const rank = numberable ? ranks.get(a.id) : undefined;
        const Icon = a.type === "image" ? ImageIcon : ATTACHMENT_ICONS[attachmentIconKind(a)];
        const previewFailed = failedPreviews.has(a.id);
        if (numberable && rank !== undefined && a.type === "image") {
          return (
            <div
              key={a.id}
              className="composer-file composer-file-image"
              data-attachment-id={a.id}
              data-image-rank={rank}
            >
              <details
                name={previewGroup}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.currentTarget.open = false;
                    previewRefs.current.get(a.id)?.focus();
                  }
                }}
              >
                <summary
                  ref={(node) => {
                    if (node) previewRefs.current.set(a.id, node);
                    else previewRefs.current.delete(a.id);
                  }}
                  aria-label={
                    lang === "ko" ? `이미지 ${rank}, ${a.name}` : `Image ${rank}, ${a.name}`
                  }
                  className="composer-file-preview nara-focus-inset"
                >
                  <span className="composer-file-thumb">
                    {!previewFailed && a.previewUrl ? (
                      <img
                        src={a.previewUrl}
                        alt={a.name}
                        className="composer-file-thumb-img"
                        onError={() =>
                          setFailedPreviews((prev) => {
                            const next = new Set(prev);
                            next.add(a.id);
                            return next;
                          })
                        }
                      />
                    ) : (
                      <ImageIcon aria-hidden="true" className="size-[var(--sz-icon-md)]" />
                    )}
                  </span>
                  <span className="composer-file-meta">
                    <span
                      className="composer-file-rank"
                      data-testid="attachment-rank-badge"
                    >
                      {`#${rank}`}
                    </span>
                    <span className="composer-file-name" title={a.name}>
                      {a.name}
                    </span>
                  </span>
                </summary>
                {!previewFailed && a.previewUrl ? (
                  <img
                    src={a.previewUrl}
                    alt={a.name}
                    className="composer-file-lightbox"
                  />
                ) : null}
              </details>
              <button
                type="button"
                className="composer-file-remove nara-focus-inset"
                aria-label={
                  lang === "ko"
                    ? `이미지 ${rank}, ${a.name} 빼기`
                    : `Remove image ${rank}, ${a.name}`
                }
                onClick={() => onRemove(a.id)}
              >
                <X aria-hidden="true" />
              </button>
            </div>
          );
        }
        return (
          <div
            key={a.id}
            className="composer-file composer-file-generic"
            data-attachment-id={a.id}
          >
            <span className="composer-file-preview">
              <span className="composer-file-thumb">
                <Icon aria-hidden="true" />
              </span>
              <span className="composer-file-name" title={a.name}>
                {a.name}
              </span>
            </span>
            <button
              type="button"
              className="composer-file-remove nara-focus-inset"
              aria-label={lang === "ko" ? `${a.name} 제거` : `Remove ${a.name}`}
              onClick={() => onRemove(a.id)}
            >
              <X aria-hidden="true" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
