import type { Attachment } from "@codeden/contracts";
import type { ViewerImage } from "@/components/common/image-viewer";

const SAFE_IMAGE_MEDIA_TYPES = new Set([
  "image/png",
  "image/jpeg",
  "image/jpg",
  "image/gif",
  "image/webp",
  "image/avif",
  "image/bmp",
  "image/x-icon",
]);

const BASE64_PATTERN = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

function stripControlChars(value: string): string {
  let out = "";
  for (const ch of value) {
    const code = ch.codePointAt(0) ?? 0;
    if (
      code <= 0x1f ||
      code === 0x7f ||
      (code >= 0x202a && code <= 0x202e) ||
      (code >= 0x2066 && code <= 0x2069)
    ) {
      continue;
    }
    out += ch;
  }
  return out;
}

export function sanitizeAttachmentName(
  raw: string | undefined | null,
  fallback = "attachment",
): string {
  if (typeof raw !== "string") return fallback;
  const cleaned = stripControlChars(raw).trim();
  return cleaned.length > 0 ? cleaned : fallback;
}

export function isSafeImageMediaType(mediaType: string | undefined | null): boolean {
  if (typeof mediaType !== "string") return false;
  return SAFE_IMAGE_MEDIA_TYPES.has(mediaType.trim().toLowerCase());
}

export function isValidBase64(data: string): boolean {
  const compact = data.replace(/\s+/g, "");
  return compact.length > 0 && compact.length % 4 === 0 && BASE64_PATTERN.test(compact);
}

export function degradedAttachmentPlaceholder(label?: string | null): string {
  return `[Attachment unavailable: ${sanitizeAttachmentName(label, "attachment")}]`;
}

export interface DecodedTextAttachment {
  text: string;
  encoding: "utf-8" | "utf-16le" | "utf-16be" | "windows-1252" | "binary";
  degraded: boolean;
}

function decodeLatin1(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += String.fromCharCode(bytes[i] ?? 0);
  }
  return out;
}

export function decodeTextAttachmentBytes(
  bytes: Uint8Array,
  label?: string,
): DecodedTextAttachment {
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe) {
    try {
      const text = new TextDecoder("utf-16le", { fatal: true }).decode(bytes.subarray(2));
      return { text, encoding: "utf-16le", degraded: false };
    } catch {
      return { text: degradedAttachmentPlaceholder(label), encoding: "binary", degraded: true };
    }
  }
  if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
    try {
      const text = new TextDecoder("utf-16be", { fatal: true }).decode(bytes.subarray(2));
      return { text, encoding: "utf-16be", degraded: false };
    } catch {
      return { text: degradedAttachmentPlaceholder(label), encoding: "binary", degraded: true };
    }
  }
  if (bytes.includes(0)) {
    return { text: degradedAttachmentPlaceholder(label), encoding: "binary", degraded: true };
  }
  try {
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return { text, encoding: "utf-8", degraded: false };
  } catch {
    try {
      const text = new TextDecoder("windows-1252", { fatal: false }).decode(bytes);
      return { text, encoding: "windows-1252", degraded: true };
    } catch {
      return { text: decodeLatin1(bytes), encoding: "windows-1252", degraded: true };
    }
  }
}

export function attachmentFallbackLabel(attachment: Attachment): string {
  if (attachment.type === "file") {
    return sanitizeAttachmentName(attachment.name ?? attachment.path, "file");
  }
  const pathLabel =
    attachment.source && attachment.source.type === "path" ? attachment.source.path : "image";
  return sanitizeAttachmentName(attachment.name ?? pathLabel, "image");
}

/**
 * The URL an image attachment loads from, or `null` when it can only be shown by name (a file,
 * or a path the server could not map to an artifact; the browser never loads filesystem paths).
 */
export function attachmentImageSrc(
  attachment: Attachment,
  artifactUrl: (id: string) => string,
): string | null {
  if (attachment?.type !== "image" || !attachment.source) return null;
  const { source } = attachment;
  if (source.type === "base64") {
    if (!isSafeImageMediaType(attachment.mediaType)) return null;
    if (typeof source.data !== "string" || !isValidBase64(source.data)) return null;
    const mediaType = attachment.mediaType.trim().toLowerCase();
    return `data:${mediaType};base64,${source.data.replace(/\s+/g, "")}`;
  }
  if (source.type === "artifact") {
    if (typeof source.artifactId !== "string" || source.artifactId.trim().length === 0) {
      return null;
    }
    return artifactUrl(source.artifactId);
  }
  return null;
}

/**
 * The images among `attachments` for the image viewer, and each attachment's position among
 * them (`-1` for anything shown by name instead).
 */
export function attachmentGallery(
  attachments: Attachment[],
  artifactUrl: (id: string) => string,
): { images: ViewerImage[]; positions: number[] } {
  const images: ViewerImage[] = [];
  const positions = attachments.map((attachment) => {
    const src = attachmentImageSrc(attachment, artifactUrl);
    if (!src || attachment.type !== "image") return -1;
    const subtype =
      (attachment.mediaType?.split("/")[1] ?? "png").replace(/[^a-z0-9]/gi, "") || "png";
    const safeName = sanitizeAttachmentName(attachment.name, "Attached image");
    images.push({
      src,
      name: safeName,
      downloadName: attachment.name ? safeName : `image.${subtype}`,
    });
    return images.length - 1;
  });
  return { images, positions };
}
