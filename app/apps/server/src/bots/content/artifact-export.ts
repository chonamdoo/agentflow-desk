import { createHash } from "node:crypto";
import { deflateSync, inflateSync } from "node:zlib";
import {
  type P45DeliverableType,
  type P45DeliverableValidator,
  type P45ValidatableArtifact,
  type P45ValidatorFinding,
  type P45ValidatorResult,
  type SlideCardSpec,
  type SlideDeckSpec,
  SlideDeckSpecSchema,
} from "../../../../../packages/contracts/src/p45-content-media";

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const MAX_DECODED_PNG_BYTES = 64 * 1024 * 1024;
const PDF_FORBIDDEN_NAME_RE =
  /\/(?:JavaScript|JS|Launch|OpenAction|AA|SubmitForm|ImportData|RichMedia|EmbeddedFile|XFA|URI|GoToR|GoToE|Named|Rendition|Movie|Sound)(?![A-Za-z0-9])/i;
const PDF_DISALLOWED_STRUCTURE_RE = /\/(?:ObjStm|XRef|Encrypt|Filter)(?![A-Za-z0-9])/i;
const STRICT_DECIMAL_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/;
const SAFE_ICS_TZID_RE = /^[A-Za-z0-9_+-]+(?:\/[A-Za-z0-9_+-]+)*$/;
const ICS_UTC_STAMP_RE = /^\d{8}T\d{6}Z$/;
const ICS_DT_VALUE_RE = /^\d{8}T\d{6}Z?$/;

const CRC32_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i += 1) {
    let c = i;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) {
    const idx = (crc ^ (bytes[i] ?? 0)) & 0xff;
    crc = ((CRC32_TABLE[idx] ?? 0) ^ (crc >>> 8)) >>> 0;
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function makePngChunk(chunkType: string, data: Buffer): Buffer {
  const typeBuf = Buffer.from(chunkType, "ascii");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function sha256Hex(bytes: Uint8Array | string): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function escapeXmlText(raw: string): string {
  return raw
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function escapePdfText(raw: string): string {
  let out = "";
  for (const ch of raw) {
    const code = ch.codePointAt(0) ?? 0;
    if (ch === "\\" || ch === "(" || ch === ")") {
      out += `\\${ch}`;
    } else if (code >= 0x20 && code <= 0x7e) {
      out += ch;
    } else if (code > 0x7e) {
      out += `U+${code.toString(16).toUpperCase().padStart(4, "0")}`;
    } else {
      out += " ";
    }
  }
  return out;
}

export function exportSlideToPng(
  slide: SlideCardSpec,
  dimensions: { widthPx: number; heightPx: number },
): Buffer {
  const width = Math.max(64, Math.min(2048, Math.trunc(dimensions.widthPx)));
  const height = Math.max(64, Math.min(2048, Math.trunc(dimensions.heightPx)));
  const bg = slide.backgroundRgb ?? [18, 22, 34];
  const accent = slide.accentRgb ?? [99, 102, 241];
  const stride = 1 + width * 3;
  const rawScanlines = Buffer.alloc(stride * height);
  const bannerHeight = Math.max(12, Math.floor(height * 0.16));
  const headingHash = createHash("sha256").update(slide.heading, "utf8").digest();

  for (let y = 0; y < height; y += 1) {
    const rowStart = y * stride;
    rawScanlines[rowStart] = 0;
    const isBanner = y < bannerHeight;
    const isStripe = y >= bannerHeight + 12 && y < bannerHeight + 18;
    for (let x = 0; x < width; x += 1) {
      const px = rowStart + 1 + x * 3;
      if (isBanner) {
        rawScanlines[px] = accent[0];
        rawScanlines[px + 1] = accent[1];
        rawScanlines[px + 2] = accent[2];
      } else if (isStripe && x < Math.floor(width * 0.72)) {
        rawScanlines[px] = 226;
        rawScanlines[px + 1] = 232;
        rawScanlines[px + 2] = 240;
      } else {
        const mod = ((headingHash[x % headingHash.length] ?? 0) & 0x07) >>> 0;
        rawScanlines[px] = Math.min(255, bg[0] + (y % 4 === 0 ? mod : 0));
        rawScanlines[px + 1] = bg[1];
        rawScanlines[px + 2] = bg[2];
      }
    }
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const compressed = deflateSync(rawScanlines);
  return Buffer.concat([
    PNG_SIGNATURE,
    makePngChunk("IHDR", ihdr),
    makePngChunk("IDAT", compressed),
    makePngChunk("IEND", Buffer.alloc(0)),
  ]);
}

export function exportSlideDeckToPngs(rawDeck: SlideDeckSpec): Buffer[] {
  const deck = SlideDeckSpecSchema.parse(rawDeck);
  return deck.slides.map((slide) =>
    exportSlideToPng(slide, { widthPx: deck.widthPx, heightPx: deck.heightPx }),
  );
}

const SVG_XMLNS = ["http:", "", "www.w3.org", "2000", "svg"].join("/");

export function exportSlideDeckToSvg(rawDeck: SlideDeckSpec): string[] {
  const deck = SlideDeckSpecSchema.parse(rawDeck);
  return deck.slides.map((slide, idx) => {
    const bg = slide.backgroundRgb ?? [18, 22, 34];
    const accent = slide.accentRgb ?? [99, 102, 241];
    const bgCss = `rgb(${bg[0]},${bg[1]},${bg[2]})`;
    const accentCss = `rgb(${accent[0]},${accent[1]},${accent[2]})`;
    const footer = slide.footer ?? `${deck.title} (${idx + 1}/${deck.slides.length})`;
    return [
      `<svg xmlns="${SVG_XMLNS}" width="${deck.widthPx}" height="${deck.heightPx}" viewBox="0 0 ${deck.widthPx} ${deck.heightPx}">`,
      `<rect width="100%" height="100%" fill="${bgCss}"/>`,
      `<rect x="0" y="0" width="${deck.widthPx}" height="96" fill="${accentCss}"/>`,
      `<text x="36" y="60" fill="#ffffff" font-family="sans-serif" font-size="28" font-weight="700">${escapeXmlText(slide.heading)}</text>`,
      `<text x="36" y="156" fill="#e2e8f0" font-family="sans-serif" font-size="20">${escapeXmlText(slide.body)}</text>`,
      `<text x="36" y="${deck.heightPx - 36}" fill="#94a3b8" font-family="sans-serif" font-size="14">${escapeXmlText(footer)}</text>`,
      "</svg>",
    ].join("");
  });
}

export function exportSlideDeckToPdf(rawDeck: SlideDeckSpec): Buffer {
  const deck = SlideDeckSpecSchema.parse(rawDeck);
  const pageCount = deck.slides.length;
  const pageObjNums: number[] = [];
  const objects: string[] = [];

  objects.push("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
  objects.push("");
  objects.push("3 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n");

  let nextObjNum = 4;
  for (let i = 0; i < pageCount; i += 1) {
    const slide = deck.slides[i];
    if (!slide) continue;
    const pageObjNum = nextObjNum;
    const contentObjNum = nextObjNum + 1;
    nextObjNum += 2;
    pageObjNums.push(pageObjNum);

    const heading = escapePdfText(slide.heading);
    const body = escapePdfText(slide.body.slice(0, 200));
    const streamBody = [
      "BT",
      "/F1 20 Tf",
      `48 ${Math.max(120, deck.heightPx - 72)} Td`,
      `(${heading}) Tj`,
      "0 -32 Td",
      "/F1 12 Tf",
      `(${body}) Tj`,
      "ET",
    ].join("\n");
    const streamLen = Buffer.byteLength(streamBody, "ascii");

    objects.push(
      `${pageObjNum} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${deck.widthPx} ${deck.heightPx}] /Resources << /Font << /F1 3 0 R >> >> /Contents ${contentObjNum} 0 R >>\nendobj\n`,
    );
    objects.push(
      `${contentObjNum} 0 obj\n<< /Length ${streamLen} >>\nstream\n${streamBody}\nendstream\nendobj\n`,
    );
  }

  const kidsRef = pageObjNums.map((n) => `${n} 0 R`).join(" ");
  objects[1] = `2 0 obj\n<< /Type /Pages /Count ${pageCount} /Kids [${kidsRef}] >>\nendobj\n`;

  const chunks: Buffer[] = [Buffer.from("%PDF-1.4\n", "ascii")];
  const offsets: number[] = [0];
  let cursor = chunks[0]?.length ?? 0;

  for (const objStr of objects) {
    offsets.push(cursor);
    const buf = Buffer.from(objStr, "ascii");
    chunks.push(buf);
    cursor += buf.length;
  }

  const xrefOffset = cursor;
  const xrefLines = [`xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`];
  for (let i = 1; i < offsets.length; i += 1) {
    const off = offsets[i] ?? 0;
    xrefLines.push(`${String(off).padStart(10, "0")} 00000 n \n`);
  }
  const trailer = [
    `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\n`,
    `startxref\n${xrefOffset}\n`,
    "%%EOF\n",
  ].join("");
  chunks.push(Buffer.from(xrefLines.join("") + trailer, "ascii"));
  return Buffer.concat(chunks);
}

function pngChannelsForColorType(colorType: number): number | null {
  if (colorType === 0) return 1;
  if (colorType === 2) return 3;
  if (colorType === 3) return 1;
  if (colorType === 4) return 2;
  if (colorType === 6) return 4;
  return null;
}

interface DecodedPngCheck {
  readonly findings: P45ValidatorFinding[];
  readonly width: number;
  readonly height: number;
  readonly bitDepth: number;
  readonly colorType: number;
  readonly decodedBytes: number;
}

function decodeAndVerifyPngBuffer(
  buf: Buffer,
  options?: { expectedWidthPx?: number; expectedHeightPx?: number; pathPrefix?: string },
): DecodedPngCheck {
  const findings: P45ValidatorFinding[] = [];
  const path = options?.pathPrefix;
  if (buf.length < 33 || !buf.subarray(0, 8).equals(PNG_SIGNATURE)) {
    findings.push({
      code: "png_invalid_signature",
      message: "Missing valid PNG magic signature",
      ...(path ? { path } : {}),
    });
    return { findings, width: 0, height: 0, bitDepth: 0, colorType: -1, decodedBytes: 0 };
  }

  let offset = 8;
  let chunkIndex = 0;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = -1;
  let compressionMethod = -1;
  let filterMethod = -1;
  let interlaceMethod = -1;
  let sawIhdr = false;
  let sawIend = false;
  const idatChunks: Buffer[] = [];

  while (offset + 12 <= buf.length) {
    const length = buf.readUInt32BE(offset);
    const type = buf.subarray(offset + 4, offset + 8).toString("ascii");
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;
    const crcOffset = dataEnd;
    if (crcOffset + 4 > buf.length) {
      findings.push({
        code: "png_truncated_chunk",
        message: `Truncated PNG chunk ${type} at offset ${offset}`,
        ...(path ? { path } : {}),
      });
      break;
    }
    const chunkData = buf.subarray(dataStart, dataEnd);
    const expectedCrc = buf.readUInt32BE(crcOffset);
    const computedCrc = crc32(buf.subarray(offset + 4, dataEnd));
    if (expectedCrc !== computedCrc) {
      findings.push({
        code: "png_crc_mismatch",
        message: `CRC-32 mismatch in PNG chunk ${type}`,
        ...(path ? { path } : {}),
      });
    }

    if (chunkIndex === 0 && type !== "IHDR") {
      findings.push({
        code: "png_ihdr_not_first",
        message: `First PNG chunk must be IHDR, found ${type}`,
        ...(path ? { path } : {}),
      });
    }

    if (type === "IHDR") {
      if (length !== 13 || sawIhdr) {
        findings.push({
          code: "png_invalid_ihdr",
          message: "IHDR chunk length invalid or duplicated",
          ...(path ? { path } : {}),
        });
      } else {
        sawIhdr = true;
        width = chunkData.readUInt32BE(0);
        height = chunkData.readUInt32BE(4);
        bitDepth = chunkData[8] ?? 0;
        colorType = chunkData[9] ?? -1;
        compressionMethod = chunkData[10] ?? -1;
        filterMethod = chunkData[11] ?? -1;
        interlaceMethod = chunkData[12] ?? -1;
      }
    } else if (type === "IDAT") {
      idatChunks.push(chunkData);
    } else if (type === "IEND") {
      if (length !== 0) {
        findings.push({
          code: "png_invalid_iend",
          message: `PNG IEND chunk must have length 0, found ${length}`,
          ...(path ? { path } : {}),
        });
      }
      sawIend = true;
      offset = crcOffset + 4;
      break;
    }
    offset = crcOffset + 4;
    chunkIndex += 1;
  }

  if (!sawIhdr || width <= 0 || height <= 0) {
    findings.push({
      code: "png_missing_ihdr",
      message: "Valid IHDR dimensions not found",
      ...(path ? { path } : {}),
    });
  }
  if (sawIhdr && (compressionMethod !== 0 || filterMethod !== 0 || interlaceMethod !== 0)) {
    findings.push({
      code: "png_unsupported_ihdr_methods",
      message: `Unsupported PNG IHDR methods compression=${compressionMethod} filter=${filterMethod} interlace=${interlaceMethod}`,
      ...(path ? { path } : {}),
    });
  }
  if (!sawIend) {
    findings.push({
      code: "png_missing_iend",
      message: "PNG missing IEND terminator chunk",
      ...(path ? { path } : {}),
    });
  } else if (offset !== buf.length) {
    findings.push({
      code: "png_trailing_data_after_iend",
      message: `PNG contains ${buf.length - offset} unexpected trailing bytes after IEND`,
      ...(path ? { path } : {}),
    });
  }
  if (idatChunks.length === 0) {
    findings.push({
      code: "png_missing_idat",
      message: "PNG contains zero IDAT image chunks",
      ...(path ? { path } : {}),
    });
  }

  const channels = pngChannelsForColorType(colorType);
  if (channels === null || (bitDepth !== 8 && bitDepth !== 16)) {
    findings.push({
      code: "png_unsupported_format",
      message: `Unsupported PNG colorType=${colorType} bitDepth=${bitDepth}`,
      ...(path ? { path } : {}),
    });
  }

  let decodedBytes = 0;
  if (findings.length === 0 && channels !== null) {
    const bytesPerSample = bitDepth / 8;
    const stride = 1 + width * channels * bytesPerSample;
    const expectedScanlineBytes = stride * height;
    if (expectedScanlineBytes > MAX_DECODED_PNG_BYTES) {
      findings.push({
        code: "png_decoded_size_exceeded",
        message: `PNG uncompressed size ${expectedScanlineBytes} exceeds safety limit`,
        ...(path ? { path } : {}),
      });
    } else {
      try {
        const inflated = inflateSync(Buffer.concat(idatChunks), {
          maxOutputLength: MAX_DECODED_PNG_BYTES,
        });
        decodedBytes = inflated.length;
        if (inflated.length !== expectedScanlineBytes) {
          findings.push({
            code: "png_idat_length_mismatch",
            message: `Inflated IDAT bytes ${inflated.length} != expected ${expectedScanlineBytes}`,
            ...(path ? { path } : {}),
          });
        } else {
          for (let y = 0; y < height; y += 1) {
            const filterByte = inflated[y * stride] ?? 255;
            if (filterByte > 4) {
              findings.push({
                code: "png_invalid_scanline_filter",
                message: `Invalid PNG scanline filter type ${filterByte} on row ${y}`,
                ...(path ? { path } : {}),
              });
              break;
            }
          }
        }
      } catch {
        findings.push({
          code: "png_idat_inflate_failed",
          message: "Failed to decompress PNG IDAT zlib stream",
          ...(path ? { path } : {}),
        });
      }
    }
  }

  if (options?.expectedWidthPx !== undefined && width !== options.expectedWidthPx) {
    findings.push({
      code: "png_width_mismatch",
      message: `PNG width ${width} != expected ${options.expectedWidthPx}`,
      ...(path ? { path } : {}),
    });
  }
  if (options?.expectedHeightPx !== undefined && height !== options.expectedHeightPx) {
    findings.push({
      code: "png_height_mismatch",
      message: `PNG height ${height} != expected ${options.expectedHeightPx}`,
      ...(path ? { path } : {}),
    });
  }

  return { findings, width, height, bitDepth, colorType, decodedBytes };
}

function tryParseImageSetManifest(buf: Buffer): ReadonlyArray<{
  readonly vaultRef: string;
  readonly sha256: string;
  readonly width?: number;
  readonly height?: number;
}> | null {
  const firstNonSpace = buf.toString("utf8", 0, Math.min(buf.length, 64)).trimStart();
  if (!firstNonSpace.startsWith("{")) return null;
  try {
    const parsed = JSON.parse(buf.toString("utf8")) as { images?: unknown };
    if (!parsed || typeof parsed !== "object" || !Array.isArray(parsed.images)) return null;
    const entries: Array<{
      vaultRef: string;
      sha256: string;
      width?: number;
      height?: number;
    }> = [];
    for (const item of parsed.images) {
      if (
        item &&
        typeof item === "object" &&
        typeof (item as { vaultRef?: unknown }).vaultRef === "string" &&
        typeof (item as { sha256?: unknown }).sha256 === "string"
      ) {
        const rec = item as {
          vaultRef: string;
          sha256: string;
          width?: unknown;
          height?: unknown;
        };
        entries.push({
          vaultRef: rec.vaultRef,
          sha256: rec.sha256,
          ...(typeof rec.width === "number" ? { width: rec.width } : {}),
          ...(typeof rec.height === "number" ? { height: rec.height } : {}),
        });
      }
    }
    return entries;
  } catch {
    return null;
  }
}

export class PngImageValidator implements P45DeliverableValidator {
  readonly id = "p45.png-decoder";
  readonly version = "1.0.0";
  readonly deliverableType = "image_set" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);

    if (sha256Hex(buf) !== artifact.artifactSha256.toLowerCase()) {
      findings.push({
        code: "png_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }

    const expectedWidthPx =
      typeof artifact.spec?.expectedWidthPx === "number"
        ? artifact.spec.expectedWidthPx
        : typeof artifact.spec?.expectedWidth === "number"
          ? artifact.spec.expectedWidth
          : undefined;
    const expectedHeightPx =
      typeof artifact.spec?.expectedHeightPx === "number"
        ? artifact.spec.expectedHeightPx
        : typeof artifact.spec?.expectedHeight === "number"
          ? artifact.spec.expectedHeight
          : undefined;

    const manifestImages = tryParseImageSetManifest(buf);
    if (manifestImages !== null) {
      if (manifestImages.length === 0) {
        findings.push({
          code: "png_manifest_empty_images",
          message: "image_set manifest must contain at least one image entry",
        });
        return { validatorId: this.id, version: this.version, pass: false, findings };
      }
      if (!artifact.vault) {
        findings.push({
          code: "png_manifest_missing_vault",
          message: "Vault is required to decode PNG blobs referenced by image_set manifest",
        });
        return { validatorId: this.id, version: this.version, pass: false, findings };
      }
      let pngCount = 0;
      for (let i = 0; i < manifestImages.length; i += 1) {
        const item = manifestImages[i];
        if (!item) continue;
        const blob = artifact.vault.get(item.vaultRef);
        if (!blob) {
          findings.push({
            code: "png_manifest_missing_blob",
            message: `Image ${i} vaultRef '${item.vaultRef}' not found`,
            path: `images[${i}].vaultRef`,
          });
          continue;
        }
        const blobBuf = Buffer.from(blob.bytes);
        if (sha256Hex(blobBuf) !== item.sha256.toLowerCase()) {
          findings.push({
            code: "png_manifest_hash_mismatch",
            message: `Image ${i} blob SHA-256 does not match manifest entry`,
            path: `images[${i}].sha256`,
          });
        }
        const isPng = blobBuf.length >= 8 && blobBuf.subarray(0, 8).equals(PNG_SIGNATURE);
        const isJpeg =
          blobBuf.length >= 4 &&
          blobBuf[0] === 0xff &&
          blobBuf[1] === 0xd8 &&
          blobBuf[2] === 0xff &&
          blobBuf[blobBuf.length - 2] === 0xff &&
          blobBuf[blobBuf.length - 1] === 0xd9;
        const isWebp =
          blobBuf.length >= 12 &&
          blobBuf.subarray(0, 4).toString("ascii") === "RIFF" &&
          blobBuf.subarray(8, 12).toString("ascii") === "WEBP";
        if (isPng) {
          pngCount += 1;
          const decoded = decodeAndVerifyPngBuffer(blobBuf, {
            expectedWidthPx: expectedWidthPx ?? item.width,
            expectedHeightPx: expectedHeightPx ?? item.height,
            pathPrefix: `images[${i}]`,
          });
          findings.push(...decoded.findings);
        } else if (!isJpeg && !isWebp) {
          findings.push({
            code: "png_manifest_unsupported_image_format",
            message: `Image ${i} blob lacks valid PNG, JPEG, or WebP binary signature`,
            path: `images[${i}].vaultRef`,
          });
        }
      }
      return {
        validatorId: this.id,
        version: this.version,
        pass: findings.length === 0,
        findings,
        metadata: { manifestImageCount: manifestImages.length, verifiedPngCount: pngCount },
      };
    }

    const decoded = decodeAndVerifyPngBuffer(buf, { expectedWidthPx, expectedHeightPx });
    findings.push(...decoded.findings);
    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: {
        width: decoded.width,
        height: decoded.height,
        bitDepth: decoded.bitDepth,
        colorType: decoded.colorType,
        decodedBytes: decoded.decodedBytes,
      },
    };
  }
}

function decodePdfNameHexEscapes(latin1: string): string {
  return latin1.replace(/\/[^\s<>()[\]{}/%]+/g, (nameToken) =>
    nameToken.replace(/#([0-9a-fA-F]{2})/g, (_match, hex: string) =>
      String.fromCharCode(Number.parseInt(hex, 16)),
    ),
  );
}

export class PdfDocumentValidator implements P45DeliverableValidator {
  readonly id = "p45.pdf-decoder";
  readonly version = "1.0.0";
  readonly deliverableType = "pdf" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);
    if (sha256Hex(buf) !== artifact.artifactSha256.toLowerCase()) {
      findings.push({
        code: "pdf_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }
    const rawText = buf.toString("latin1");
    if (!/^%PDF-1\.[0-4](?:\r?\n|$)/.test(rawText)) {
      findings.push({
        code: "pdf_invalid_header",
        message: "PDF must start with supported %PDF-1.0..1.4 header",
      });
    }
    if (!rawText.includes("%%EOF")) {
      findings.push({ code: "pdf_missing_eof", message: "Missing %%EOF trailer marker" });
    }

    const decodedNamesText = decodePdfNameHexEscapes(rawText);
    if (PDF_DISALLOWED_STRUCTURE_RE.test(decodedNamesText)) {
      findings.push({
        code: "pdf_disallowed_structure_forbidden",
        message: "PDF contains forbidden /ObjStm, /XRef, /Encrypt, or /Filter operator",
      });
    }
    if (PDF_FORBIDDEN_NAME_RE.test(decodedNamesText)) {
      findings.push({
        code: "pdf_active_script_forbidden",
        message: "PDF contains forbidden active JavaScript/Launch/OpenAction operator",
      });
    }

    const pagesMatch = /\/Type\s*\/Pages(?![A-Za-z0-9])[\s\S]*?\/Count\s+(\d+)/.exec(
      decodedNamesText,
    );
    const declaredCount = pagesMatch ? Number(pagesMatch[1]) : 0;
    const pageObjects = decodedNamesText.match(/\/Type\s*\/Page(?![A-Za-z0-9])/g) ?? [];
    if (!pagesMatch || declaredCount < 1) {
      findings.push({
        code: "pdf_missing_pages_tree",
        message: "PDF missing valid /Type /Pages with positive /Count",
      });
    } else if (pageObjects.length !== declaredCount) {
      findings.push({
        code: "pdf_page_count_mismatch",
        message: `PDF /Pages /Count (${declaredCount}) != actual /Type /Page objects (${pageObjects.length})`,
      });
    }
    const expectedPageCount = artifact.spec?.expectedPageCount;
    if (typeof expectedPageCount === "number" && declaredCount !== expectedPageCount) {
      findings.push({
        code: "pdf_expected_page_count_mismatch",
        message: `PDF page count ${declaredCount} != expected ${expectedPageCount}`,
      });
    }
    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { declaredCount, actualPageObjects: pageObjects.length },
    };
  }
}

export function parseRfc4180Csv(rawInput: string): string[][] {
  const input = rawInput.startsWith("\uFEFF") ? rawInput.slice(1) : rawInput;
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;
  let fieldStarted = false;
  let i = 0;

  while (i < input.length) {
    const ch = input[i] ?? "";
    if (inQuotes) {
      if (ch === '"') {
        if (input[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        if (i < input.length) {
          const after = input[i];
          if (after !== "," && after !== "\r" && after !== "\n") {
            throw new Error(`Unexpected character '${after ?? ""}' after closing quote`);
          }
        }
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }

    if (ch === '"') {
      if (fieldStarted) {
        throw new Error("Unexpected quote in unquoted CSV field");
      }
      inQuotes = true;
      fieldStarted = true;
      i += 1;
      continue;
    }
    if (ch === ",") {
      row.push(field);
      field = "";
      fieldStarted = false;
      i += 1;
      continue;
    }
    if (ch === "\r" || ch === "\n") {
      if (ch === "\r" && input[i + 1] === "\n") i += 1;
      row.push(field);
      rows.push(row);
      row = [];
      field = "";
      fieldStarted = false;
      i += 1;
      continue;
    }
    field += ch;
    fieldStarted = true;
    i += 1;
  }

  if (inQuotes) {
    throw new Error("Unterminated quoted CSV field");
  }
  if (fieldStarted || row.length > 0) {
    row.push(field);
    rows.push(row);
  }
  return rows;
}

export class CsvReconcileValidator implements P45DeliverableValidator {
  readonly id = "p45.csv-reconcile";
  readonly version = "1.0.0";
  readonly deliverableType = "csv" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);
    if (sha256Hex(buf) !== artifact.artifactSha256.toLowerCase()) {
      findings.push({
        code: "csv_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }
    let rows: string[][];
    try {
      rows = parseRfc4180Csv(buf.toString("utf8"));
    } catch (err) {
      findings.push({
        code: "csv_parse_error",
        message: err instanceof Error ? err.message : "CSV parse failed",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    const header = rows[0] ?? [];
    const dataRows = rows.slice(1);
    if (header.length === 0) {
      findings.push({ code: "csv_empty", message: "CSV has no header row" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    for (let idx = 0; idx < dataRows.length; idx += 1) {
      const r = dataRows[idx];
      if (r && r.length !== header.length) {
        findings.push({
          code: "csv_column_count_mismatch",
          message: `CSV row ${idx + 2} has ${r.length} columns, expected ${header.length}`,
        });
      }
    }

    const requiredColumns = artifact.spec?.requiredColumns;
    if (Array.isArray(requiredColumns)) {
      for (const col of requiredColumns) {
        if (typeof col === "string" && !header.includes(col)) {
          findings.push({
            code: "csv_missing_required_column",
            message: `CSV missing required column ${col}`,
          });
        }
      }
    }

    const minRows = artifact.spec?.minRows;
    if (typeof minRows === "number" && dataRows.length < minRows) {
      findings.push({
        code: "csv_insufficient_rows",
        message: `CSV has ${dataRows.length} data rows, expected at least ${minRows}`,
      });
    }

    const computedTotals: Record<string, number> = {};
    const reconcileTotals = artifact.spec?.reconcileTotals;
    const tolerance =
      typeof artifact.spec?.tolerance === "number" && Number.isFinite(artifact.spec.tolerance)
        ? Math.max(0, artifact.spec.tolerance)
        : 1e-6;

    if (reconcileTotals !== undefined) {
      if (
        !reconcileTotals ||
        typeof reconcileTotals !== "object" ||
        Array.isArray(reconcileTotals)
      ) {
        findings.push({
          code: "csv_invalid_reconcile_spec",
          message:
            "reconcileTotals spec must be a plain object mapping column names to finite numbers",
        });
      } else {
        for (const [colName, expectedVal] of Object.entries(
          reconcileTotals as Record<string, unknown>,
        )) {
          if (typeof expectedVal !== "number" || !Number.isFinite(expectedVal)) {
            findings.push({
              code: "csv_invalid_reconcile_expected_total",
              message: `Expected total for column ${colName} must be a finite number`,
            });
            continue;
          }
          const colIdx = header.indexOf(colName);
          if (colIdx < 0) {
            findings.push({
              code: "csv_reconcile_column_missing",
              message: `Reconciliation column ${colName} not found in CSV header`,
            });
            continue;
          }
          let sum = 0;
          let badValue = false;
          for (let r = 0; r < dataRows.length; r += 1) {
            const rawCell = (dataRows[r]?.[colIdx] ?? "").trim();
            if (!STRICT_DECIMAL_RE.test(rawCell)) {
              findings.push({
                code: "csv_non_numeric_reconcile_cell",
                message: `Non-numeric value "${rawCell}" in column ${colName} row ${r + 2}`,
              });
              badValue = true;
              break;
            }
            const parsedNum = Number(rawCell);
            if (!Number.isFinite(parsedNum)) {
              findings.push({
                code: "csv_non_numeric_reconcile_cell",
                message: `Non-finite numeric value "${rawCell}" in column ${colName} row ${r + 2}`,
              });
              badValue = true;
              break;
            }
            sum += parsedNum;
          }
          computedTotals[colName] = sum;
          if (!badValue && Math.abs(sum - expectedVal) > tolerance) {
            findings.push({
              code: "csv_reconcile_total_mismatch",
              message: `Column ${colName} sum ${sum} does not match expected total ${expectedVal}`,
            });
          }
        }
      }
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { headerCount: header.length, dataRowCount: dataRows.length, computedTotals },
    };
  }
}

function stripIcsControlChars(raw: string): string {
  let out = "";
  for (const ch of raw) {
    const code = ch.charCodeAt(0);
    if (
      (code >= 0x00 && code <= 0x08) ||
      code === 0x0b ||
      code === 0x0c ||
      (code >= 0x0e && code <= 0x1f) ||
      code === 0x7f
    ) {
      continue;
    }
    out += ch;
  }
  return out;
}

function escapeIcsText(raw: string): string {
  const cleaned = stripIcsControlChars(raw);
  return cleaned
    .replaceAll("\\", "\\\\")
    .replaceAll("\r\n", "\\n")
    .replaceAll("\r", "\\n")
    .replaceAll("\n", "\\n")
    .replaceAll(";", "\\;")
    .replaceAll(",", "\\,");
}

function foldIcsLine(line: string): string {
  if (Buffer.byteLength(line, "utf8") <= 75) return line;
  const parts: string[] = [];
  let current = "";
  let currentLimit = 75;
  for (const ch of line) {
    const nextLen = Buffer.byteLength(current + ch, "utf8");
    if (nextLen > currentLimit && current.length > 0) {
      parts.push(current);
      current = ` ${ch}`;
      currentLimit = 75;
    } else {
      current += ch;
    }
  }
  if (current.length > 0) {
    parts.push(current);
  }
  return parts.join("\r\n");
}

function isValidIanaTimeZone(tzid: string): boolean {
  if (!SAFE_ICS_TZID_RE.test(tzid)) return false;
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: tzid });
    return true;
  } catch {
    return false;
  }
}

function parseOffsetMinutes(offsetStr: string): number {
  const match = /^([+-])(\d{2})(\d{2})$/.exec(offsetStr);
  if (!match) return 0;
  const sign = match[1] === "-" ? -1 : 1;
  return sign * (Number(match[2]) * 60 + Number(match[3]));
}

function resolveIcsOffsetAt(tzid: string, utcDate: Date): string {
  const formatter = new Intl.DateTimeFormat("en-US", {
    timeZone: tzid,
    timeZoneName: "shortOffset",
  });
  const parts = formatter.formatToParts(utcDate);
  const tzPart = parts.find((p) => p.type === "timeZoneName")?.value ?? "GMT";
  if (tzPart === "GMT" || tzPart === "UTC") return "+0000";
  const match = /^GMT([+-])(\d{1,2})(?::(\d{2}))?$/.exec(tzPart);
  if (!match) return "+0000";
  const sign = match[1] ?? "+";
  const hours = (match[2] ?? "00").padStart(2, "0");
  const mins = (match[3] ?? "00").padStart(2, "0");
  return `${sign}${hours}${mins}`;
}

function parseIcsDateTimeUtcApprox(dt: string): Date {
  const year = Number(dt.slice(0, 4));
  const month = Number(dt.slice(4, 6));
  const day = Number(dt.slice(6, 8));
  const hour = Number(dt.slice(9, 11));
  const minute = Number(dt.slice(11, 13));
  const second = Number(dt.slice(13, 15));
  return new Date(Date.UTC(year, month - 1, day, hour, minute, second));
}

function formatUtcIcsStamp(date: Date): string {
  const yyyy = String(date.getUTCFullYear()).padStart(4, "0");
  const mm = String(date.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(date.getUTCDate()).padStart(2, "0");
  const hh = String(date.getUTCHours()).padStart(2, "0");
  const mi = String(date.getUTCMinutes()).padStart(2, "0");
  const ss = String(date.getUTCSeconds()).padStart(2, "0");
  return `${yyyy}${mm}${dd}T${hh}${mi}${ss}Z`;
}

export function buildLocalIcsCalendarDraft(input: {
  readonly uid: string;
  readonly summary: string;
  readonly dtStart: string;
  readonly dtEnd: string;
  readonly tzid: string;
  readonly dtStampUtc?: string;
  readonly description?: string;
}): string {
  if (!isValidIanaTimeZone(input.tzid)) {
    throw new RangeError(`Invalid IANA ICS TZID: ${input.tzid}`);
  }
  if (!ICS_DT_VALUE_RE.test(input.dtStart) || !ICS_DT_VALUE_RE.test(input.dtEnd)) {
    throw new RangeError("ICS dtStart and dtEnd must match YYYYMMDDTHHMMSS[Z]");
  }

  const refDate = parseIcsDateTimeUtcApprox(input.dtStart);
  const eventOffset = input.dtStart.endsWith("Z")
    ? "+0000"
    : resolveIcsOffsetAt(input.tzid, refDate);
  const derivedStamp = input.dtStart.endsWith("Z")
    ? input.dtStart
    : formatUtcIcsStamp(new Date(refDate.getTime() - parseOffsetMinutes(eventOffset) * 60_000));
  const dtStamp = input.dtStampUtc ?? derivedStamp;
  if (!ICS_UTC_STAMP_RE.test(dtStamp)) {
    throw new RangeError("ICS dtStampUtc must match UTC YYYYMMDDTHHMMSSZ");
  }

  const usesTzid = !input.dtStart.endsWith("Z") || !input.dtEnd.endsWith("Z");
  const startProp = input.dtStart.endsWith("Z")
    ? `DTSTART:${input.dtStart}`
    : `DTSTART;TZID=${input.tzid}:${input.dtStart}`;
  const endProp = input.dtEnd.endsWith("Z")
    ? `DTEND:${input.dtEnd}`
    : `DTEND;TZID=${input.tzid}:${input.dtEnd}`;

  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:AgentFlow-Desk-Local-Calendar-Draft-1.0",
  ];
  if (usesTzid) {
    const year = refDate.getUTCFullYear();
    const janOffset = resolveIcsOffsetAt(input.tzid, new Date(Date.UTC(year, 0, 1, 12, 0, 0)));
    const julOffset = resolveIcsOffsetAt(input.tzid, new Date(Date.UTC(year, 6, 1, 12, 0, 0)));
    const stdOffset =
      parseOffsetMinutes(janOffset) <= parseOffsetMinutes(julOffset) ? janOffset : julOffset;
    const isDaylightAtEvent = eventOffset !== stdOffset;

    lines.push("BEGIN:VTIMEZONE", `TZID:${input.tzid}`);
    lines.push(
      "BEGIN:STANDARD",
      "DTSTART:19700101T000000",
      `TZOFFSETFROM:${stdOffset}`,
      `TZOFFSETTO:${stdOffset}`,
      "END:STANDARD",
    );
    if (isDaylightAtEvent) {
      lines.push(
        "BEGIN:DAYLIGHT",
        `DTSTART:${input.dtStart.slice(0, 8)}T000000`,
        `TZOFFSETFROM:${stdOffset}`,
        `TZOFFSETTO:${eventOffset}`,
        "END:DAYLIGHT",
      );
    }
    lines.push("END:VTIMEZONE");
  }
  lines.push(
    "BEGIN:VEVENT",
    `UID:${escapeIcsText(input.uid)}`,
    `DTSTAMP:${dtStamp}`,
    startProp,
    endProp,
    `SUMMARY:${escapeIcsText(input.summary)}`,
  );
  if (input.description) {
    lines.push(`DESCRIPTION:${escapeIcsText(input.description)}`);
  }
  lines.push("END:VEVENT", "END:VCALENDAR");
  return `${lines.map(foldIcsLine).join("\r\n")}\r\n`;
}

function splitAndUnfoldIcsLines(raw: string): {
  readonly rawLines: readonly string[];
  readonly unfolded: readonly string[];
} {
  const normalized = raw.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  const rawLines = normalized.split("\n");
  const unfolded: string[] = [];
  for (const line of rawLines) {
    if ((line.startsWith(" ") || line.startsWith("\t")) && unfolded.length > 0) {
      const prev = unfolded[unfolded.length - 1] ?? "";
      unfolded[unfolded.length - 1] = prev + line.slice(1);
    } else if (line.length > 0) {
      unfolded.push(line);
    }
  }
  return { rawLines, unfolded };
}

function parseIcsContentLine(line: string): {
  readonly propName: string;
  readonly params: string;
  readonly value: string;
} | null {
  const colonIdx = line.indexOf(":");
  if (colonIdx <= 0) return null;
  const head = line.slice(0, colonIdx);
  const value = line.slice(colonIdx + 1);
  const semiIdx = head.indexOf(";");
  const propName = (semiIdx >= 0 ? head.slice(0, semiIdx) : head).trim().toUpperCase();
  const params = semiIdx >= 0 ? head.slice(semiIdx + 1) : "";
  return { propName, params, value };
}

function extractTzidParam(params: string): string | null {
  const match = /(?:^|;)TZID=([^;]+)/i.exec(params);
  return match?.[1]?.trim() ?? null;
}

export class IcsCalendarValidator implements P45DeliverableValidator {
  readonly id = "p45.ics-calendar";
  readonly version = "1.0.0";
  readonly deliverableType = "calendar_ics" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);
    if (sha256Hex(buf) !== artifact.artifactSha256.toLowerCase()) {
      findings.push({
        code: "ics_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }
    const { rawLines, unfolded: lines } = splitAndUnfoldIcsLines(buf.toString("utf8"));
    for (let idx = 0; idx < rawLines.length; idx += 1) {
      const rawLine = rawLines[idx] ?? "";
      if (rawLine.length > 0 && Buffer.byteLength(rawLine, "utf8") > 75) {
        findings.push({
          code: "ics_line_exceeds_75_octets",
          message: `ICS raw line ${idx + 1} exceeds RFC-5545 75-octet limit`,
        });
        break;
      }
    }

    const firstUpper = (lines[0] ?? "").trim().toUpperCase();
    const lastUpper = (lines[lines.length - 1] ?? "").trim().toUpperCase();
    if (firstUpper !== "BEGIN:VCALENDAR" || lastUpper !== "END:VCALENDAR") {
      findings.push({
        code: "ics_invalid_envelope",
        message: "ICS must start with BEGIN:VCALENDAR and end with END:VCALENDAR",
      });
    }
    if (!lines.some((l) => l.trim().toUpperCase() === "VERSION:2.0")) {
      findings.push({ code: "ics_missing_version", message: "ICS missing VERSION:2.0" });
    }

    const sendApproved = artifact.spec?.sendApproved === true;
    const definedTimezones = new Set<string>();
    const referencedTimezones = new Set<string>();
    let inTimezone = false;
    let inEvent = false;
    let eventCount = 0;
    let attendeeCount = 0;
    let curUid = "";
    let curDtStamp = "";
    let curDtStart = "";
    let curDtEnd = "";
    let curSummary = "";
    let curHasTzOrUtc = false;

    for (const line of lines) {
      const parsed = parseIcsContentLine(line);
      if (!parsed) continue;
      const upperVal = parsed.value.trim().toUpperCase();

      if (parsed.propName === "ATTENDEE") {
        attendeeCount += 1;
        if (!sendApproved) {
          findings.push({
            code: "ics_attendee_auto_invite_forbidden",
            message: "ICS calendar draft forbids ATTENDEE auto-invites without send approval",
          });
        }
      }
      if (parsed.propName === "ORGANIZER" && !sendApproved) {
        findings.push({
          code: "ics_organizer_invite_forbidden",
          message: "ICS calendar draft forbids ORGANIZER scheduling header without send approval",
        });
      }
      if (parsed.propName === "METHOD" && !sendApproved && upperVal !== "PUBLISH") {
        findings.push({
          code: "ics_method_request_forbidden",
          message: `ICS METHOD:${upperVal} is forbidden without send approval`,
        });
      }

      if (parsed.propName === "BEGIN" && upperVal === "VTIMEZONE") {
        inTimezone = true;
        continue;
      }
      if (parsed.propName === "END" && upperVal === "VTIMEZONE") {
        inTimezone = false;
        continue;
      }
      if (inTimezone && parsed.propName === "TZID") {
        definedTimezones.add(parsed.value.trim());
        continue;
      }

      if (parsed.propName === "BEGIN" && upperVal === "VEVENT") {
        inEvent = true;
        eventCount += 1;
        curUid = "";
        curDtStamp = "";
        curDtStart = "";
        curDtEnd = "";
        curSummary = "";
        curHasTzOrUtc = false;
        continue;
      }
      if (parsed.propName === "END" && upperVal === "VEVENT") {
        if (!curUid) {
          findings.push({ code: "ics_missing_uid", message: `VEVENT #${eventCount} missing UID` });
        }
        if (!curDtStamp || !ICS_UTC_STAMP_RE.test(curDtStamp)) {
          findings.push({
            code: "ics_missing_or_invalid_dtstamp",
            message: `VEVENT #${eventCount} requires UTC DTSTAMP (YYYYMMDDTHHMMSSZ)`,
          });
        }
        if (!curDtStart) {
          findings.push({
            code: "ics_missing_dtstart",
            message: `VEVENT #${eventCount} missing DTSTART`,
          });
        }
        if (!curDtEnd) {
          findings.push({
            code: "ics_missing_dtend",
            message: `VEVENT #${eventCount} missing DTEND`,
          });
        }
        if (!curHasTzOrUtc) {
          findings.push({
            code: "ics_missing_tzid_or_utc",
            message: `VEVENT #${eventCount} DTSTART must specify TZID or UTC Z`,
          });
        }
        if (!curSummary) {
          findings.push({
            code: "ics_missing_summary",
            message: `VEVENT #${eventCount} missing SUMMARY`,
          });
        }
        if (curDtStart && curDtEnd && curDtEnd <= curDtStart) {
          findings.push({
            code: "ics_invalid_time_range",
            message: `VEVENT #${eventCount} DTEND must be after DTSTART`,
          });
        }
        inEvent = false;
        continue;
      }
      if (!inEvent) continue;

      if (parsed.propName === "UID") curUid = parsed.value.trim();
      if (parsed.propName === "DTSTAMP") curDtStamp = parsed.value.trim();
      if (parsed.propName === "SUMMARY") curSummary = parsed.value.trim();
      if (parsed.propName === "DTSTART") {
        curDtStart = parsed.value.trim();
        const tzid = extractTzidParam(parsed.params);
        if (tzid) {
          if (!isValidIanaTimeZone(tzid)) {
            findings.push({
              code: "ics_invalid_tzid",
              message: `Invalid IANA TZID parameter '${tzid}'`,
            });
          } else {
            referencedTimezones.add(tzid);
            curHasTzOrUtc = true;
          }
        } else if (curDtStart.endsWith("Z")) {
          curHasTzOrUtc = true;
        }
      }
      if (parsed.propName === "DTEND") {
        curDtEnd = parsed.value.trim();
        const tzid = extractTzidParam(parsed.params);
        if (tzid) {
          if (!isValidIanaTimeZone(tzid)) {
            findings.push({
              code: "ics_invalid_tzid",
              message: `Invalid IANA TZID parameter '${tzid}'`,
            });
          } else {
            referencedTimezones.add(tzid);
          }
        }
      }
    }

    for (const tzid of referencedTimezones) {
      if (!definedTimezones.has(tzid)) {
        findings.push({
          code: "ics_missing_vtimezone",
          message: `ICS references TZID=${tzid} without a matching VTIMEZONE component`,
        });
      }
    }

    if (eventCount === 0 || inEvent || inTimezone) {
      findings.push({
        code: "ics_missing_or_unclosed_vevent",
        message: "ICS must contain at least one properly closed VEVENT",
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { eventCount, attendeeCount, definedTimezones: [...definedTimezones] },
    };
  }
}

export function createP45ContentDeliverableValidators(): readonly P45DeliverableValidator[] {
  return Object.freeze([
    new PngImageValidator(),
    new PdfDocumentValidator(),
    new CsvReconcileValidator(),
    new IcsCalendarValidator(),
  ]);
}

function createCompositeDeliverableValidator(
  primary: P45DeliverableValidator,
  secondary: P45DeliverableValidator,
): P45DeliverableValidator {
  return {
    id: `${primary.id}+${secondary.id}`,
    version: `${primary.version}+${secondary.version}`,
    deliverableType: primary.deliverableType,
    validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
      const primaryRes = primary.validate(artifact);
      const secondaryRes = secondary.validate(artifact);
      return {
        validatorId: `${primary.id}+${secondary.id}`,
        version: `${primary.version}+${secondary.version}`,
        pass: primaryRes.pass && secondaryRes.pass,
        findings: [...primaryRes.findings, ...secondaryRes.findings],
        metadata: {
          ...(primaryRes.metadata ?? {}),
          ...(secondaryRes.metadata ?? {}),
        },
      };
    },
  };
}

export function composeDeliverableValidators(
  existing: readonly P45DeliverableValidator[],
  additional: readonly P45DeliverableValidator[],
): readonly P45DeliverableValidator[] {
  const byType = new Map<P45DeliverableType, P45DeliverableValidator>();
  for (const validator of existing) {
    const prev = byType.get(validator.deliverableType);
    byType.set(
      validator.deliverableType,
      prev ? createCompositeDeliverableValidator(prev, validator) : validator,
    );
  }
  for (const validator of additional) {
    const prev = byType.get(validator.deliverableType);
    if (!prev) {
      byType.set(validator.deliverableType, validator);
    } else if (prev.id !== validator.id && !prev.id.split("+").includes(validator.id)) {
      byType.set(validator.deliverableType, createCompositeDeliverableValidator(prev, validator));
    }
  }
  return Object.freeze([...byType.values()]);
}
