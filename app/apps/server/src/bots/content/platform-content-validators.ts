import {
  type PlatformContentPayload,
  PlatformContentPayloadSchema,
  type PlatformMediaItem,
  type PlatformValidationIssue,
  type PlatformValidationReport,
  PlatformValidationReportSchema,
} from "../../../../../packages/contracts/src/p45-content-media";

const GRAPHEME_SEGMENTER = new Intl.Segmenter("en", { granularity: "grapheme" });
const X_URL_OR_BARE_DOMAIN_RE =
  /(?<![@\w.\x2f-])(?:https?:\x2f\x2f[^\s<>()[\]{}"']+|(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+(?:com|org|net|io|co|ai|dev|app|edu|gov|kr|jp|uk|de|fr|me|tv|gg|xyz|info|biz|tech|cloud|news|blog|shop|site|online|store|live|link|page|ly|to|cc|us|ca|au|in|cn|br|es|it|nl|se|ch|pl|ru|eu|mil)(?![a-z0-9-])(?::\d{1,5})?(?:\x2f[^\s<>()[\]{}"']*)?)/gi;
const TRAILING_URL_PUNCT_RE = /[.,!?;:'")\]}]+$/;
const HASHTAG_RE = /#[\p{L}\p{N}_]+/gu;
const EMOJI_GRAPHEME_RE =
  /\p{Extended_Pictographic}|^[#*0-9]\uFE0F?\u20E3$|^\p{Regional_Indicator}{2}$/u;
const X_WEIGHTED_URL_LENGTH = 23;

export function countGraphemes(text: string): number {
  let count = 0;
  for (const _segment of GRAPHEME_SEGMENTER.segment(text)) {
    count += 1;
  }
  return count;
}

function isSingleWeightTwitterV3CodePoint(cp: number): boolean {
  return (
    (cp >= 0x0000 && cp <= 0x10ff) ||
    (cp >= 0x2000 && cp <= 0x200d) ||
    (cp >= 0x2010 && cp <= 0x201f) ||
    (cp >= 0x2032 && cp <= 0x2037)
  );
}

function measurePlainXWeightedSlice(slice: string): number {
  let weighted = 0;
  for (const { segment } of GRAPHEME_SEGMENTER.segment(slice)) {
    if (EMOJI_GRAPHEME_RE.test(segment)) {
      weighted += 2;
      continue;
    }
    for (const cpChar of segment) {
      const cp = cpChar.codePointAt(0) ?? 0;
      weighted += isSingleWeightTwitterV3CodePoint(cp) ? 1 : 2;
    }
  }
  return weighted;
}

export function computeXWeightedLength(text: string): number {
  let weighted = 0;
  let lastIndex = 0;
  X_URL_OR_BARE_DOMAIN_RE.lastIndex = 0;
  for (const match of text.matchAll(X_URL_OR_BARE_DOMAIN_RE)) {
    const start = match.index ?? 0;
    const rawMatched = match[0];
    const trimmedUrl = rawMatched.replace(TRAILING_URL_PUNCT_RE, "");
    const end = start + trimmedUrl.length;
    if (trimmedUrl.length === 0) continue;
    weighted += measurePlainXWeightedSlice(text.slice(lastIndex, start));
    weighted += X_WEIGHTED_URL_LENGTH;
    lastIndex = end;
  }
  weighted += measurePlainXWeightedSlice(text.slice(lastIndex));
  return weighted;
}

function isRatioNear(ratio: number, target: number, tolerance = 0.04): boolean {
  return Math.abs(ratio - target) <= tolerance;
}

function isSupportedInstagramAspect(item: PlatformMediaItem): boolean {
  if (item.widthPx === undefined || item.heightPx === undefined) return false;
  const ratio = item.widthPx / item.heightPx;
  return (
    isRatioNear(ratio, 1, 0.05) ||
    isRatioNear(ratio, 4 / 5, 0.04) ||
    isRatioNear(ratio, 9 / 16, 0.04)
  );
}

function isSupportedYouTubeShortAspect(item: PlatformMediaItem): boolean {
  if (item.widthPx === undefined || item.heightPx === undefined) return false;
  const ratio = item.widthPx / item.heightPx;
  return isRatioNear(ratio, 9 / 16, 0.04) || isRatioNear(ratio, 1, 0.05);
}

export function validatePlatformContent(
  rawPayload: PlatformContentPayload,
): PlatformValidationReport {
  const payload = PlatformContentPayloadSchema.parse(rawPayload);
  const issues: PlatformValidationIssue[] = [];

  if (payload.platform === "x") {
    const weightedLength = computeXWeightedLength(payload.text);
    if (weightedLength === 0 && payload.media.length === 0) {
      issues.push({
        code: "x_empty_post",
        severity: "error",
        field: "text",
        message: "X post must include text or media",
      });
    }
    if (weightedLength > 280) {
      issues.push({
        code: "x_weighted_length_exceeded",
        severity: "error",
        field: "text",
        message: `X post weighted length ${weightedLength} exceeds 280`,
      });
    }
    const videos = payload.media.filter((m) => m.kind === "video").length;
    const images = payload.media.filter((m) => m.kind === "image").length;
    const pdfs = payload.media.filter((m) => m.kind === "pdf").length;
    if (pdfs > 0) {
      issues.push({
        code: "x_pdf_unsupported",
        severity: "error",
        field: "media",
        message: "X does not support PDF attachments",
      });
    }
    if (videos > 1 || (videos === 1 && images > 0)) {
      issues.push({
        code: "x_video_mix_forbidden",
        severity: "error",
        field: "media",
        message: "X allows at most 1 video and cannot mix video with images",
      });
    }
    if (images > 4) {
      issues.push({
        code: "x_image_limit_exceeded",
        severity: "error",
        field: "media",
        message: `X allows at most 4 images, received ${images}`,
      });
    }
    return PlatformValidationReportSchema.parse({
      platform: "x",
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      metrics: {
        weightedLength,
        graphemeLength: countGraphemes(payload.text),
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "threads") {
    const graphemeLength = countGraphemes(payload.text);
    const textAttachmentLength =
      payload.textAttachment !== undefined ? countGraphemes(payload.textAttachment) : undefined;
    if (graphemeLength === 0 && payload.media.length === 0 && !textAttachmentLength) {
      issues.push({
        code: "threads_empty_post",
        severity: "error",
        field: "text",
        message: "Threads post must include body, textAttachment, or media",
      });
    }
    if (graphemeLength > 500) {
      issues.push({
        code: "threads_body_limit_exceeded",
        severity: "error",
        field: "text",
        message: `Threads body length ${graphemeLength} exceeds 500 characters`,
      });
    }
    if (textAttachmentLength !== undefined && textAttachmentLength > 10_000) {
      issues.push({
        code: "threads_text_attachment_limit_exceeded",
        severity: "error",
        field: "textAttachment",
        message: `Threads textAttachment length ${textAttachmentLength} exceeds 10000 characters`,
      });
    }
    if (payload.media.some((m) => m.kind === "pdf")) {
      issues.push({
        code: "threads_pdf_unsupported",
        severity: "error",
        field: "media",
        message: "Threads does not support PDF attachments",
      });
    }
    if (payload.media.length > 20) {
      issues.push({
        code: "threads_carousel_limit_exceeded",
        severity: "error",
        field: "media",
        message: `Threads carousel allows 2..20 items, received ${payload.media.length}`,
      });
    }
    return PlatformValidationReportSchema.parse({
      platform: "threads",
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      metrics: {
        graphemeLength,
        ...(textAttachmentLength !== undefined ? { textAttachmentLength } : {}),
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "linkedin") {
    const graphemeLength = countGraphemes(payload.text);
    if (graphemeLength === 0 && payload.media.length === 0) {
      issues.push({
        code: "linkedin_empty_post",
        severity: "error",
        field: "text",
        message: "LinkedIn post must include text or media",
      });
    }
    if (graphemeLength > 3_000) {
      issues.push({
        code: "linkedin_body_limit_exceeded",
        severity: "error",
        field: "text",
        message: `LinkedIn body length ${graphemeLength} exceeds 3000 characters`,
      });
    }
    const first210 = [...GRAPHEME_SEGMENTER.segment(payload.text)]
      .slice(0, 210)
      .map((s) => s.segment)
      .join("");
    const hook210Advisory = graphemeLength > 210 && !first210.includes("\n");
    if (hook210Advisory) {
      issues.push({
        code: "linkedin_hook_210_advisory",
        severity: "advisory",
        field: "text",
        message: "First 210 characters have no line break before LinkedIn fold",
      });
    }
    const pdfs = payload.media.filter((m) => m.kind === "pdf").length;
    const videos = payload.media.filter((m) => m.kind === "video").length;
    const images = payload.media.filter((m) => m.kind === "image").length;
    if (pdfs > 1 || (pdfs === 1 && (videos > 0 || images > 0))) {
      issues.push({
        code: "linkedin_pdf_mix_forbidden",
        severity: "error",
        field: "media",
        message: "LinkedIn PDF document carousel cannot mix with other media items",
      });
    }
    if (videos > 1 || (videos === 1 && images > 0)) {
      issues.push({
        code: "linkedin_video_mix_forbidden",
        severity: "error",
        field: "media",
        message: "LinkedIn allows at most 1 video and cannot mix video with images",
      });
    }
    if (images > 20) {
      issues.push({
        code: "linkedin_image_limit_exceeded",
        severity: "error",
        field: "media",
        message: `LinkedIn allows at most 20 images, received ${images}`,
      });
    }
    return PlatformValidationReportSchema.parse({
      platform: "linkedin",
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      hook210Advisory,
      metrics: {
        graphemeLength,
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "instagram") {
    const graphemeLength = countGraphemes(payload.caption);
    const hashtagCount = (payload.caption.match(HASHTAG_RE) ?? []).length;
    if (graphemeLength > 2_200) {
      issues.push({
        code: "instagram_caption_limit_exceeded",
        severity: "error",
        field: "caption",
        message: `Instagram caption length ${graphemeLength} exceeds 2200 characters`,
      });
    }
    if (hashtagCount > 30) {
      issues.push({
        code: "instagram_hashtag_limit_exceeded",
        severity: "error",
        field: "caption",
        message: `Instagram caption has ${hashtagCount} hashtags (max 30)`,
      });
    }
    if (payload.media.length === 0) {
      issues.push({
        code: "instagram_media_required",
        severity: "error",
        field: "media",
        message: "Instagram post requires at least 1 image or video",
      });
    }
    if (payload.media.length > 20) {
      issues.push({
        code: "instagram_carousel_limit_exceeded",
        severity: "error",
        field: "media",
        message: `Instagram allows at most 20 media items, received ${payload.media.length}`,
      });
    }
    if (payload.media.some((m) => m.kind === "pdf")) {
      issues.push({
        code: "instagram_pdf_unsupported",
        severity: "error",
        field: "media",
        message: "Instagram does not support PDF uploads",
      });
    }
    for (let idx = 0; idx < payload.media.length; idx += 1) {
      const item = payload.media[idx];
      if (!item || item.kind === "pdf") continue;
      if (item.widthPx === undefined || item.heightPx === undefined) {
        issues.push({
          code: "instagram_media_dimensions_required",
          severity: "error",
          field: `media[${idx}]`,
          message: `Instagram media[${idx}] requires widthPx and heightPx to verify aspect ratio`,
        });
      } else if (!isSupportedInstagramAspect(item)) {
        issues.push({
          code: "instagram_aspect_ratio_invalid",
          severity: "error",
          field: `media[${idx}]`,
          message: `Instagram media[${idx}] aspect ratio must be 1:1, 4:5, or 9:16`,
        });
      }
    }
    return PlatformValidationReportSchema.parse({
      platform: "instagram",
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      metrics: {
        graphemeLength,
        hashtagCount,
        mediaCount: payload.media.length,
      },
    });
  }

  const titleLength = countGraphemes(payload.title);
  const descriptionUtf8Bytes = Buffer.byteLength(payload.description, "utf8");
  if (titleLength === 0) {
    issues.push({
      code: "youtube_title_required",
      severity: "error",
      field: "title",
      message: "YouTube title is required",
    });
  }
  if (titleLength > 100) {
    issues.push({
      code: "youtube_title_limit_exceeded",
      severity: "error",
      field: "title",
      message: `YouTube title length ${titleLength} exceeds 100 characters`,
    });
  }
  if (descriptionUtf8Bytes > 5_000) {
    issues.push({
      code: "youtube_description_bytes_exceeded",
      severity: "error",
      field: "description",
      message: `YouTube description is ${descriptionUtf8Bytes} UTF-8 bytes (max 5000)`,
    });
  }
  if (payload.isShort) {
    const video = payload.media.find((m) => m.kind === "video");
    if (!video) {
      issues.push({
        code: "youtube_short_video_required",
        severity: "error",
        field: "media",
        message: "YouTube Shorts requires a video item",
      });
    } else {
      if (video.durationSec === undefined) {
        issues.push({
          code: "youtube_short_duration_required",
          severity: "error",
          field: "media[0].durationSec",
          message: "YouTube Shorts video requires durationSec metadata to verify <= 180s limit",
        });
      } else if (video.durationSec > 180) {
        issues.push({
          code: "youtube_short_duration_exceeded",
          severity: "error",
          field: "media[0].durationSec",
          message: `YouTube Shorts duration ${video.durationSec}s exceeds 180s`,
        });
      }
      if (video.widthPx === undefined || video.heightPx === undefined) {
        issues.push({
          code: "youtube_short_dimensions_required",
          severity: "error",
          field: "media[0]",
          message: "YouTube Shorts video requires widthPx and heightPx to verify aspect ratio",
        });
      } else if (!isSupportedYouTubeShortAspect(video)) {
        issues.push({
          code: "youtube_short_aspect_invalid",
          severity: "error",
          field: "media[0]",
          message: "YouTube Shorts aspect ratio must be vertical 9:16 or square 1:1",
        });
      }
    }
  }
  return PlatformValidationReportSchema.parse({
    platform: "youtube",
    valid: issues.every((i) => i.severity !== "error"),
    issues,
    metrics: {
      titleLength,
      descriptionUtf8Bytes,
      mediaCount: payload.media.length,
    },
  });
}
