import { createHash } from "node:crypto";
import { deflateSync, inflateSync } from "node:zlib";
import {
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
const PDF_ACTIVE_ACTION_RE = /\/(?:JavaScript|JS|Launch|OpenAction|AA|SubmitForm|ImportData)\b/;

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

function escapePdfAscii(raw: string): string {
  let out = "";
  for (const ch of raw) {
    const code = ch.charCodeAt(0);
    if (ch === "\\" || ch === "(" || ch === ")") {
      out += `\\${ch}`;
    } else if (code >= 0x20 && code <= 0x7e) {
      out += ch;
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

    const heading = escapePdfAscii(slide.heading);
    const body = escapePdfAscii(slide.body.slice(0, 200));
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

export class PngImageValidator implements P45DeliverableValidator {
  readonly id = "p45.png-decoder";
  readonly version = "1.0.0";
  readonly deliverableType = "image_set" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);

    if (sha256Hex(buf) !== artifact.artifactSha256) {
      findings.push({
        code: "png_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }
    if (buf.length < 33 || !buf.subarray(0, 8).equals(PNG_SIGNATURE)) {
      findings.push({
        code: "png_invalid_signature",
        message: "Missing valid PNG magic signature",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    let offset = 8;
    let width = 0;
    let height = 0;
    let bitDepth = 0;
    let colorType = -1;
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
        });
      }

      if (type === "IHDR") {
        if (length !== 13 || sawIhdr) {
          findings.push({
            code: "png_invalid_ihdr",
            message: "IHDR chunk length invalid or duplicated",
          });
        } else {
          sawIhdr = true;
          width = chunkData.readUInt32BE(0);
          height = chunkData.readUInt32BE(4);
          bitDepth = chunkData[8] ?? 0;
          colorType = chunkData[9] ?? -1;
        }
      } else if (type === "IDAT") {
        idatChunks.push(chunkData);
      } else if (type === "IEND") {
        sawIend = true;
        offset = crcOffset + 4;
        break;
      }
      offset = crcOffset + 4;
    }

    if (!sawIhdr || width <= 0 || height <= 0) {
      findings.push({ code: "png_missing_ihdr", message: "Valid IHDR dimensions not found" });
    }
    if (!sawIend) {
      findings.push({ code: "png_missing_iend", message: "PNG missing IEND terminator chunk" });
    }
    if (idatChunks.length === 0) {
      findings.push({ code: "png_missing_idat", message: "PNG contains zero IDAT image chunks" });
    }

    const channels = pngChannelsForColorType(colorType);
    if (channels === null || (bitDepth !== 8 && bitDepth !== 16)) {
      findings.push({
        code: "png_unsupported_format",
        message: `Unsupported PNG colorType=${colorType} bitDepth=${bitDepth}`,
      });
    }

    let decodedBytes = 0;
    if (findings.length === 0 && channels !== null) {
      const bytesPerSample = bitDepth / 8;
      const expectedScanlineBytes = (1 + width * channels * bytesPerSample) * height;
      if (expectedScanlineBytes > MAX_DECODED_PNG_BYTES) {
        findings.push({
          code: "png_decoded_size_exceeded",
          message: `PNG uncompressed size ${expectedScanlineBytes} exceeds safety limit`,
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
            });
          }
        } catch {
          findings.push({
            code: "png_idat_inflate_failed",
            message: "Failed to decompress PNG IDAT zlib stream",
          });
        }
      }
    }

    const expectedWidth = artifact.spec?.expectedWidthPx;
    if (typeof expectedWidth === "number" && width !== expectedWidth) {
      findings.push({
        code: "png_width_mismatch",
        message: `PNG width ${width} != expected ${expectedWidth}`,
      });
    }
    const expectedHeight = artifact.spec?.expectedHeightPx;
    if (typeof expectedHeight === "number" && height !== expectedHeight) {
      findings.push({
        code: "png_height_mismatch",
        message: `PNG height ${height} != expected ${expectedHeight}`,
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { width, height, bitDepth, colorType, decodedBytes },
    };
  }
}

export class PdfDocumentValidator implements P45DeliverableValidator {
  readonly id = "p45.pdf-decoder";
  readonly version = "1.0.0";
  readonly deliverableType = "pdf" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);
    if (sha256Hex(buf) !== artifact.artifactSha256) {
      findings.push({
        code: "pdf_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }
    const text = buf.toString("latin1");
    if (!text.startsWith("%PDF-1.") && !text.startsWith("%PDF-2.")) {
      findings.push({ code: "pdf_invalid_header", message: "Missing valid %PDF- header" });
    }
    if (!text.includes("%%EOF")) {
      findings.push({ code: "pdf_missing_eof", message: "Missing %%EOF trailer marker" });
    }
    if (PDF_ACTIVE_ACTION_RE.test(text)) {
      findings.push({
        code: "pdf_active_script_forbidden",
        message: "PDF contains forbidden active JavaScript/Launch/OpenAction operator",
      });
    }
    const pagesMatch = /\/Type\s*\/Pages\b[\s\S]*?\/Count\s+(\d+)/.exec(text);
    const declaredCount = pagesMatch ? Number(pagesMatch[1]) : 0;
    const pageObjects = text.match(/\/Type\s*\/Page\b(?!s)/g) ?? [];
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

export function parseRfc4180Csv(input: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;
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
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }

    if (ch === '"') {
      if (field.length > 0) {
        throw new Error("Unexpected quote in unquoted CSV field");
      }
      inQuotes = true;
      i += 1;
      continue;
    }
    if (ch === ",") {
      row.push(field);
      field = "";
      i += 1;
      continue;
    }
    if (ch === "\r" || ch === "\n") {
      if (ch === "\r" && input[i + 1] === "\n") i += 1;
      row.push(field);
      rows.push(row);
      row = [];
      field = "";
      i += 1;
      continue;
    }
    field += ch;
    i += 1;
  }

  if (inQuotes) {
    throw new Error("Unterminated quoted CSV field");
  }
  if (field.length > 0 || row.length > 0) {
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
    if (sha256Hex(buf) !== artifact.artifactSha256) {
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

    if (reconcileTotals && typeof reconcileTotals === "object") {
      for (const [colName, expectedVal] of Object.entries(
        reconcileTotals as Record<string, unknown>,
      )) {
        if (typeof expectedVal !== "number" || !Number.isFinite(expectedVal)) continue;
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
          const parsedNum = Number(rawCell);
          if (rawCell === "" || !Number.isFinite(parsedNum)) {
            findings.push({
              code: "csv_non_numeric_reconcile_cell",
              message: `Non-numeric value "${rawCell}" in column ${colName} row ${r + 2}`,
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

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { headerCount: header.length, dataRowCount: dataRows.length, computedTotals },
    };
  }
}

function escapeIcsText(raw: string): string {
  return raw
    .replaceAll("\\", "\\\\")
    .replaceAll("\r\n", "\\n")
    .replaceAll("\n", "\\n")
    .replaceAll(";", "\\;")
    .replaceAll(",", "\\,");
}

export function buildLocalIcsCalendarDraft(input: {
  readonly uid: string;
  readonly summary: string;
  readonly dtStart: string;
  readonly dtEnd: string;
  readonly tzid: string;
  readonly description?: string;
}): string {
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
    "BEGIN:VEVENT",
    `UID:${escapeIcsText(input.uid)}`,
    startProp,
    endProp,
    `SUMMARY:${escapeIcsText(input.summary)}`,
  ];
  if (input.description) {
    lines.push(`DESCRIPTION:${escapeIcsText(input.description)}`);
  }
  lines.push("END:VEVENT", "END:VCALENDAR", "");
  return lines.join("\r\n");
}

function unfoldIcsLines(raw: string): string[] {
  const normalized = raw.replace(/\r\n/g, "\n");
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
  return unfolded;
}

export class IcsCalendarValidator implements P45DeliverableValidator {
  readonly id = "p45.ics-calendar";
  readonly version = "1.0.0";
  readonly deliverableType = "email_draft" as const;

  validate(artifact: P45ValidatableArtifact): P45ValidatorResult {
    const findings: P45ValidatorFinding[] = [];
    const buf = Buffer.from(artifact.bytes);
    if (sha256Hex(buf) !== artifact.artifactSha256) {
      findings.push({
        code: "ics_sha256_mismatch",
        message: "Artifact bytes do not match declared artifactSha256",
      });
    }
    const lines = unfoldIcsLines(buf.toString("utf8"));
    if (lines[0] !== "BEGIN:VCALENDAR" || lines[lines.length - 1] !== "END:VCALENDAR") {
      findings.push({
        code: "ics_invalid_envelope",
        message: "ICS must start with BEGIN:VCALENDAR and end with END:VCALENDAR",
      });
    }
    if (!lines.some((l) => l === "VERSION:2.0")) {
      findings.push({ code: "ics_missing_version", message: "ICS missing VERSION:2.0" });
    }

    const sendApproved = artifact.spec?.sendApproved === true;
    let inEvent = false;
    let eventCount = 0;
    let attendeeCount = 0;
    let curUid = "";
    let curDtStart = "";
    let curDtEnd = "";
    let curSummary = "";
    let curHasTzOrUtc = false;

    for (const line of lines) {
      if (line === "BEGIN:VEVENT") {
        inEvent = true;
        eventCount += 1;
        curUid = "";
        curDtStart = "";
        curDtEnd = "";
        curSummary = "";
        curHasTzOrUtc = false;
        continue;
      }
      if (line === "END:VEVENT") {
        if (!curUid) {
          findings.push({ code: "ics_missing_uid", message: `VEVENT #${eventCount} missing UID` });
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
      if (line.startsWith("UID:")) curUid = line.slice(4).trim();
      if (line.startsWith("SUMMARY:")) curSummary = line.slice(8).trim();
      if (line.startsWith("DTSTART")) {
        const colonIdx = line.indexOf(":");
        if (colonIdx > 0) {
          curDtStart = line.slice(colonIdx + 1).trim();
          const params = line.slice(0, colonIdx);
          if (params.includes("TZID=") || curDtStart.endsWith("Z")) {
            curHasTzOrUtc = true;
          }
        }
      }
      if (line.startsWith("DTEND")) {
        const colonIdx = line.indexOf(":");
        if (colonIdx > 0) curDtEnd = line.slice(colonIdx + 1).trim();
      }
      if (line.startsWith("ATTENDEE")) {
        attendeeCount += 1;
        if (!sendApproved) {
          findings.push({
            code: "ics_attendee_auto_invite_forbidden",
            message: "ICS calendar draft forbids ATTENDEE auto-invites without send approval",
          });
        }
      }
    }

    if (eventCount === 0 || inEvent) {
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
      metadata: { eventCount, attendeeCount },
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

export function composeDeliverableValidators<T extends { readonly id: string }>(
  existing: readonly T[],
  additional: readonly T[],
): readonly T[] {
  const seen = new Set(existing.map((v) => v.id));
  const merged = [...existing];
  for (const validator of additional) {
    if (!seen.has(validator.id)) {
      seen.add(validator.id);
      merged.push(validator);
    }
  }
  return Object.freeze(merged);
}
