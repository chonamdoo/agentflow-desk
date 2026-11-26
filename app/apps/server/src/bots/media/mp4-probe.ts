import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { type FileHandle, lstat, open } from "node:fs/promises";
import { MediaProbePayloadSchema } from "../receipts/receipt-validators";

const MAX_FTYP_BYTES = 64 * 1024;
const MAX_MOOV_BYTES = 16 * 1024 * 1024;
const MAX_BOX_DEPTH = 16;
const MAX_BOX_COUNT = 100_000;
const HASH_CHUNK_BYTES = 64 * 1024;

export type Mp4ProbeErrorCode =
  | "invalid_path"
  | "empty_input"
  | "missing_ftyp"
  | "invalid_box"
  | "box_too_large"
  | "missing_moov"
  | "missing_mdat"
  | "missing_mvhd"
  | "missing_video_track"
  | "missing_media_samples"
  | "invalid_dimensions"
  | "invalid_duration"
  | "invalid_fps"
  | "missing_codec";

export class Mp4ProbeError extends Error {
  readonly code: Mp4ProbeErrorCode;

  constructor(code: Mp4ProbeErrorCode, message: string) {
    super(message);
    this.name = "Mp4ProbeError";
    this.code = code;
  }
}

export interface Mp4ProbeResult {
  readonly durationMs: number;
  readonly durationSec: number;
  readonly width: number;
  readonly height: number;
  readonly videoCodec: string;
  readonly audioCodec?: string;
  readonly fps: number;
  readonly hasAudioTrack: boolean;
  readonly bytes: number;
  readonly sha256: string;
}

export interface MediaProbePayload {
  readonly mediaVaultRef: string;
  readonly mediaSha256: string;
  readonly durationSec: number;
  readonly width: number;
  readonly height: number;
  readonly videoCodec: string;
  readonly audioCodec?: string;
  readonly fps: number;
  readonly hasAudioTrack: boolean;
}

interface BoxSlice {
  readonly type: string;
  readonly start: number;
  readonly payloadStart: number;
  readonly end: number;
}

interface ParsedMvhd {
  readonly timescale: number;
  readonly duration: number;
}

interface ParsedMdhd {
  readonly timescale: number;
  readonly duration: number;
}

interface ParsedStsd {
  readonly codec: string;
  readonly visualWidth: number;
  readonly visualHeight: number;
}

interface ParsedStts {
  readonly totalSamples: number;
  readonly totalDelta: number;
}

interface ParsedStsz {
  readonly sampleCount: number;
  readonly uniformSampleSize: number;
  readonly sampleSizes: Uint32Array | null;
  readonly nonZeroSampleCount: number;
}

interface ParsedStscEntry {
  readonly firstChunk: number;
  readonly samplesPerChunk: number;
}

interface ByteRange {
  readonly start: number;
  readonly end: number;
}

interface ParsedTrack {
  readonly handlerType: string | null;
  readonly tkhdWidth: number;
  readonly tkhdHeight: number;
  readonly mdhd: ParsedMdhd | null;
  readonly stsd: ParsedStsd | null;
  readonly stts: ParsedStts | null;
  readonly stsz: ParsedStsz | null;
  readonly stsc: readonly ParsedStscEntry[] | null;
  readonly chunkOffsets: readonly number[];
}

function readUint16BE(buf: Uint8Array, offset: number): number {
  return ((buf[offset] ?? 0) << 8) | (buf[offset + 1] ?? 0);
}

function readUint32BE(buf: Uint8Array, offset: number): number {
  return (
    (((buf[offset] ?? 0) << 24) |
      ((buf[offset + 1] ?? 0) << 16) |
      ((buf[offset + 2] ?? 0) << 8) |
      (buf[offset + 3] ?? 0)) >>>
    0
  );
}

function readUint64BESafe(buf: Uint8Array, offset: number): number {
  const high = readUint32BE(buf, offset);
  const low = readUint32BE(buf, offset + 4);
  const value = high * 4_294_967_296 + low;
  if (!Number.isSafeInteger(value)) {
    throw new Mp4ProbeError("invalid_box", "MP4 64-bit integer exceeds safe integer range");
  }
  return value;
}

function readFourCC(buf: Uint8Array, offset: number): string {
  if (offset + 4 > buf.length) {
    throw new Mp4ProbeError("invalid_box", "Truncated 4CC field in MP4 box");
  }
  let out = "";
  for (let i = 0; i < 4; i += 1) {
    const code = buf[offset + i] ?? 0;
    if (code < 0x20 || code > 0x7e) {
      throw new Mp4ProbeError("invalid_box", "Non-printable 4CC type in MP4 box");
    }
    out += String.fromCharCode(code);
  }
  return out;
}

function iterBoxesInRange(
  buf: Uint8Array,
  rangeStart: number,
  rangeEnd: number,
  counter: { count: number },
): BoxSlice[] {
  const boxes: BoxSlice[] = [];
  let pos = rangeStart;
  while (pos < rangeEnd) {
    counter.count += 1;
    if (counter.count > MAX_BOX_COUNT) {
      throw new Mp4ProbeError("invalid_box", "MP4 box count limit exceeded");
    }
    if (pos + 8 > rangeEnd) {
      throw new Mp4ProbeError("invalid_box", "Truncated MP4 box header");
    }
    const size32 = readUint32BE(buf, pos);
    const type = readFourCC(buf, pos + 4);
    let headerSize = 8;
    let boxSize: number;
    if (size32 === 1) {
      if (pos + 16 > rangeEnd) {
        throw new Mp4ProbeError("invalid_box", "Truncated MP4 extended box size");
      }
      headerSize = 16;
      boxSize = readUint64BESafe(buf, pos + 8);
      if (boxSize < 16) {
        throw new Mp4ProbeError("invalid_box", "Invalid MP4 extended box size");
      }
    } else if (size32 === 0) {
      boxSize = rangeEnd - pos;
    } else {
      if (size32 < 8) {
        throw new Mp4ProbeError("invalid_box", "Invalid MP4 box size smaller than header");
      }
      boxSize = size32;
    }
    const boxEnd = pos + boxSize;
    if (boxEnd > rangeEnd || boxEnd <= pos) {
      throw new Mp4ProbeError("invalid_box", `MP4 box '${type}' extends beyond container boundary`);
    }
    boxes.push({
      type,
      start: pos,
      payloadStart: pos + headerSize,
      end: boxEnd,
    });
    pos = boxEnd;
  }
  return boxes;
}

function validateFtypPayload(buf: Uint8Array, start: number, end: number): void {
  if (end - start < 8) {
    throw new Mp4ProbeError("missing_ftyp", "MP4 ftyp box payload is too short");
  }
  readFourCC(buf, start);
}

function parseMvhd(buf: Uint8Array, start: number, end: number): ParsedMvhd {
  const len = end - start;
  if (len < 20) {
    throw new Mp4ProbeError("missing_mvhd", "Truncated mvhd box");
  }
  const version = buf[start] ?? 0;
  if (version === 0) {
    return {
      timescale: readUint32BE(buf, start + 12),
      duration: readUint32BE(buf, start + 16),
    };
  }
  if (version === 1) {
    if (len < 32) {
      throw new Mp4ProbeError("missing_mvhd", "Truncated v1 mvhd box");
    }
    return {
      timescale: readUint32BE(buf, start + 20),
      duration: readUint64BESafe(buf, start + 24),
    };
  }
  throw new Mp4ProbeError("missing_mvhd", `Unsupported mvhd version ${version}`);
}

function parseTkhd(
  buf: Uint8Array,
  start: number,
  end: number,
): { readonly width: number; readonly height: number } {
  const len = end - start;
  if (len < 84) {
    throw new Mp4ProbeError("invalid_box", "Truncated tkhd box");
  }
  const version = buf[start] ?? 0;
  if (version === 0) {
    return {
      width: readUint32BE(buf, start + 76) >>> 16,
      height: readUint32BE(buf, start + 80) >>> 16,
    };
  }
  if (version === 1) {
    if (len < 96) {
      throw new Mp4ProbeError("invalid_box", "Truncated v1 tkhd box");
    }
    return {
      width: readUint32BE(buf, start + 88) >>> 16,
      height: readUint32BE(buf, start + 92) >>> 16,
    };
  }
  throw new Mp4ProbeError("invalid_box", `Unsupported tkhd version ${version}`);
}

function parseMdhd(buf: Uint8Array, start: number, end: number): ParsedMdhd {
  const len = end - start;
  if (len < 20) {
    throw new Mp4ProbeError("invalid_box", "Truncated mdhd box");
  }
  const version = buf[start] ?? 0;
  if (version === 0) {
    return {
      timescale: readUint32BE(buf, start + 12),
      duration: readUint32BE(buf, start + 16),
    };
  }
  if (version === 1) {
    if (len < 32) {
      throw new Mp4ProbeError("invalid_box", "Truncated v1 mdhd box");
    }
    return {
      timescale: readUint32BE(buf, start + 20),
      duration: readUint64BESafe(buf, start + 24),
    };
  }
  throw new Mp4ProbeError("invalid_box", `Unsupported mdhd version ${version}`);
}

function parseHdlr(buf: Uint8Array, start: number, end: number): string {
  if (end - start < 12) {
    throw new Mp4ProbeError("invalid_box", "Truncated hdlr box");
  }
  return readFourCC(buf, start + 8);
}

function parseStsd(buf: Uint8Array, start: number, end: number): ParsedStsd | null {
  const len = end - start;
  if (len < 16) return null;
  const entryCount = readUint32BE(buf, start + 4);
  if (entryCount === 0) return null;
  const entryStart = start + 8;
  const entrySize = readUint32BE(buf, entryStart);
  if (entrySize < 16 || entryStart + entrySize > end) {
    throw new Mp4ProbeError("invalid_box", "Invalid stsd sample entry size");
  }
  const codec = readFourCC(buf, entryStart + 4).trim();
  if (codec.length === 0) return null;
  const visualWidth = entrySize >= 36 ? readUint16BE(buf, entryStart + 32) : 0;
  const visualHeight = entrySize >= 36 ? readUint16BE(buf, entryStart + 34) : 0;
  return { codec, visualWidth, visualHeight };
}

function parseStts(buf: Uint8Array, start: number, end: number): ParsedStts | null {
  const len = end - start;
  if (len < 8) return null;
  const entryCount = readUint32BE(buf, start + 4);
  if (entryCount === 0) return null;
  const required = 8 + entryCount * 8;
  if (required > len) {
    throw new Mp4ProbeError("invalid_box", "Truncated stts entry table");
  }
  let totalSamples = 0;
  let totalDelta = 0;
  for (let i = 0; i < entryCount; i += 1) {
    const entryOffset = start + 8 + i * 8;
    const sampleCount = readUint32BE(buf, entryOffset);
    const sampleDelta = readUint32BE(buf, entryOffset + 4);
    totalSamples += sampleCount;
    totalDelta += sampleCount * sampleDelta;
    if (!Number.isSafeInteger(totalSamples) || !Number.isSafeInteger(totalDelta)) {
      throw new Mp4ProbeError("invalid_box", "stts sample accumulator overflow");
    }
  }
  return { totalSamples, totalDelta };
}

function parseStsz(buf: Uint8Array, start: number, end: number): ParsedStsz {
  const len = end - start;
  if (len < 12) {
    throw new Mp4ProbeError("invalid_box", "Truncated stsz box");
  }
  const sampleSize = readUint32BE(buf, start + 4);
  const sampleCount = readUint32BE(buf, start + 8);
  if (sampleCount === 0) {
    return {
      sampleCount: 0,
      uniformSampleSize: sampleSize,
      sampleSizes: null,
      nonZeroSampleCount: 0,
    };
  }
  if (sampleSize > 0) {
    return {
      sampleCount,
      uniformSampleSize: sampleSize,
      sampleSizes: null,
      nonZeroSampleCount: sampleCount,
    };
  }
  const required = 12 + sampleCount * 4;
  if (required > len) {
    throw new Mp4ProbeError("invalid_box", "Truncated stsz entry table");
  }
  const sampleSizes = new Uint32Array(sampleCount);
  let nonZeroSampleCount = 0;
  for (let i = 0; i < sampleCount; i += 1) {
    const size = readUint32BE(buf, start + 12 + i * 4);
    sampleSizes[i] = size;
    if (size > 0) {
      nonZeroSampleCount += 1;
    }
  }
  return { sampleCount, uniformSampleSize: 0, sampleSizes, nonZeroSampleCount };
}

function parseStsc(buf: Uint8Array, start: number, end: number): readonly ParsedStscEntry[] {
  const len = end - start;
  if (len < 8) {
    throw new Mp4ProbeError("invalid_box", "Truncated stsc box");
  }
  const entryCount = readUint32BE(buf, start + 4);
  const required = 8 + entryCount * 12;
  if (required > len) {
    throw new Mp4ProbeError("invalid_box", "Truncated stsc entry table");
  }
  const entries: ParsedStscEntry[] = [];
  for (let i = 0; i < entryCount; i += 1) {
    const entryOffset = start + 8 + i * 12;
    entries.push({
      firstChunk: readUint32BE(buf, entryOffset),
      samplesPerChunk: readUint32BE(buf, entryOffset + 4),
    });
  }
  return entries;
}

function parseStco(buf: Uint8Array, start: number, end: number): readonly number[] {
  const len = end - start;
  if (len < 8) {
    throw new Mp4ProbeError("invalid_box", "Truncated stco box");
  }
  const entryCount = readUint32BE(buf, start + 4);
  const required = 8 + entryCount * 4;
  if (required > len) {
    throw new Mp4ProbeError("invalid_box", "Truncated stco entry table");
  }
  const offsets: number[] = [];
  for (let i = 0; i < entryCount; i += 1) {
    offsets.push(readUint32BE(buf, start + 8 + i * 4));
  }
  return offsets;
}

function parseCo64(buf: Uint8Array, start: number, end: number): readonly number[] {
  const len = end - start;
  if (len < 8) {
    throw new Mp4ProbeError("invalid_box", "Truncated co64 box");
  }
  const entryCount = readUint32BE(buf, start + 4);
  const required = 8 + entryCount * 8;
  if (required > len) {
    throw new Mp4ProbeError("invalid_box", "Truncated co64 entry table");
  }
  const offsets: number[] = [];
  for (let i = 0; i < entryCount; i += 1) {
    offsets.push(readUint64BESafe(buf, start + 8 + i * 8));
  }
  return offsets;
}

function isRangeContainedInMdat(
  chunkStart: number,
  chunkEnd: number,
  mdatRanges: readonly ByteRange[],
): boolean {
  for (const range of mdatRanges) {
    if (chunkStart >= range.start && chunkEnd <= range.end) {
      return true;
    }
  }
  return false;
}

function hasValidTrackSampleData(
  track: ParsedTrack,
  fileBytes: number,
  mdatRanges: readonly ByteRange[],
): boolean {
  const stsz = track.stsz;
  const stsc = track.stsc;
  if (!stsz || stsz.nonZeroSampleCount < 1 || stsz.sampleCount < 1) {
    return false;
  }
  if (!stsc || stsc.length < 1 || track.chunkOffsets.length < 1 || mdatRanges.length < 1) {
    return false;
  }
  const chunkCount = track.chunkOffsets.length;
  let prevFirstChunk = 0;
  for (const entry of stsc) {
    if (
      entry.firstChunk < 1 ||
      entry.firstChunk <= prevFirstChunk ||
      entry.firstChunk > chunkCount
    ) {
      return false;
    }
    prevFirstChunk = entry.firstChunk;
  }
  if (stsc[0]?.firstChunk !== 1) {
    return false;
  }

  let stscIdx = 0;
  let sampleCursor = 0;
  let totalChunkBytes = 0;
  for (let chunkIndex = 0; chunkIndex < chunkCount; chunkIndex += 1) {
    const chunkNumber = chunkIndex + 1;
    while (
      stscIdx + 1 < stsc.length &&
      (stsc[stscIdx + 1]?.firstChunk ?? Infinity) <= chunkNumber
    ) {
      stscIdx += 1;
    }
    const samplesInChunk = stsc[stscIdx]?.samplesPerChunk ?? 0;
    if (sampleCursor + samplesInChunk > stsz.sampleCount) {
      return false;
    }
    let chunkBytes = 0;
    if (stsz.uniformSampleSize > 0) {
      chunkBytes = samplesInChunk * stsz.uniformSampleSize;
    } else if (stsz.sampleSizes !== null) {
      for (let s = 0; s < samplesInChunk; s += 1) {
        chunkBytes += stsz.sampleSizes[sampleCursor + s] ?? 0;
      }
    }
    if (!Number.isSafeInteger(chunkBytes) || chunkBytes < 0) {
      return false;
    }
    sampleCursor += samplesInChunk;

    const chunkOffset = track.chunkOffsets[chunkIndex] ?? -1;
    if (!Number.isSafeInteger(chunkOffset) || chunkOffset < 0 || chunkOffset >= fileBytes) {
      return false;
    }
    const chunkEnd = chunkOffset + chunkBytes;
    if (!Number.isSafeInteger(chunkEnd) || chunkEnd > fileBytes) {
      return false;
    }
    if (chunkBytes > 0) {
      if (!isRangeContainedInMdat(chunkOffset, chunkEnd, mdatRanges)) {
        return false;
      }
      totalChunkBytes += chunkBytes;
    }
  }
  return sampleCursor === stsz.sampleCount && totalChunkBytes > 0;
}

interface ParsedStbl {
  readonly stsd: ParsedStsd | null;
  readonly stts: ParsedStts | null;
  readonly stsz: ParsedStsz | null;
  readonly stsc: readonly ParsedStscEntry[] | null;
  readonly chunkOffsets: readonly number[];
}

function parseStbl(
  buf: Uint8Array,
  start: number,
  end: number,
  depth: number,
  counter: { count: number },
): ParsedStbl {
  if (depth > MAX_BOX_DEPTH) {
    throw new Mp4ProbeError("invalid_box", "MP4 box nesting depth exceeded");
  }
  let stsd: ParsedStsd | null = null;
  let stts: ParsedStts | null = null;
  let stsz: ParsedStsz | null = null;
  let stsc: readonly ParsedStscEntry[] | null = null;
  const chunkOffsets: number[] = [];
  for (const child of iterBoxesInRange(buf, start, end, counter)) {
    if (child.type === "stsd" && stsd === null) {
      stsd = parseStsd(buf, child.payloadStart, child.end);
    } else if (child.type === "stts" && stts === null) {
      stts = parseStts(buf, child.payloadStart, child.end);
    } else if (child.type === "stsz" && stsz === null) {
      stsz = parseStsz(buf, child.payloadStart, child.end);
    } else if (child.type === "stsc" && stsc === null) {
      stsc = parseStsc(buf, child.payloadStart, child.end);
    } else if (child.type === "stco") {
      chunkOffsets.push(...parseStco(buf, child.payloadStart, child.end));
    } else if (child.type === "co64") {
      chunkOffsets.push(...parseCo64(buf, child.payloadStart, child.end));
    }
  }
  return { stsd, stts, stsz, stsc, chunkOffsets };
}

function parseMinf(
  buf: Uint8Array,
  start: number,
  end: number,
  depth: number,
  counter: { count: number },
): ParsedStbl {
  if (depth > MAX_BOX_DEPTH) {
    throw new Mp4ProbeError("invalid_box", "MP4 box nesting depth exceeded");
  }
  for (const child of iterBoxesInRange(buf, start, end, counter)) {
    if (child.type === "stbl") {
      return parseStbl(buf, child.payloadStart, child.end, depth + 1, counter);
    }
  }
  return { stsd: null, stts: null, stsz: null, stsc: null, chunkOffsets: [] };
}

function parseMdia(
  buf: Uint8Array,
  start: number,
  end: number,
  depth: number,
  counter: { count: number },
): {
  readonly handlerType: string | null;
  readonly mdhd: ParsedMdhd | null;
  readonly stsd: ParsedStsd | null;
  readonly stts: ParsedStts | null;
  readonly stsz: ParsedStsz | null;
  readonly stsc: readonly ParsedStscEntry[] | null;
  readonly chunkOffsets: readonly number[];
} {
  if (depth > MAX_BOX_DEPTH) {
    throw new Mp4ProbeError("invalid_box", "MP4 box nesting depth exceeded");
  }
  let handlerType: string | null = null;
  let mdhd: ParsedMdhd | null = null;
  let stsd: ParsedStsd | null = null;
  let stts: ParsedStts | null = null;
  let stsz: ParsedStsz | null = null;
  let stsc: readonly ParsedStscEntry[] | null = null;
  let chunkOffsets: readonly number[] = [];
  for (const child of iterBoxesInRange(buf, start, end, counter)) {
    if (child.type === "hdlr") {
      handlerType = parseHdlr(buf, child.payloadStart, child.end);
    } else if (child.type === "mdhd") {
      mdhd = parseMdhd(buf, child.payloadStart, child.end);
    } else if (child.type === "minf") {
      const minfResult = parseMinf(buf, child.payloadStart, child.end, depth + 1, counter);
      stsd = minfResult.stsd;
      stts = minfResult.stts;
      stsz = minfResult.stsz;
      stsc = minfResult.stsc;
      chunkOffsets = minfResult.chunkOffsets;
    }
  }
  return { handlerType, mdhd, stsd, stts, stsz, stsc, chunkOffsets };
}

function parseTrak(
  buf: Uint8Array,
  start: number,
  end: number,
  depth: number,
  counter: { count: number },
): ParsedTrack {
  if (depth > MAX_BOX_DEPTH) {
    throw new Mp4ProbeError("invalid_box", "MP4 box nesting depth exceeded");
  }
  let tkhdWidth = 0;
  let tkhdHeight = 0;
  let handlerType: string | null = null;
  let mdhd: ParsedMdhd | null = null;
  let stsd: ParsedStsd | null = null;
  let stts: ParsedStts | null = null;
  let stsz: ParsedStsz | null = null;
  let stsc: readonly ParsedStscEntry[] | null = null;
  let chunkOffsets: readonly number[] = [];

  for (const child of iterBoxesInRange(buf, start, end, counter)) {
    if (child.type === "tkhd") {
      const dims = parseTkhd(buf, child.payloadStart, child.end);
      tkhdWidth = dims.width;
      tkhdHeight = dims.height;
    } else if (child.type === "mdia") {
      const mdia = parseMdia(buf, child.payloadStart, child.end, depth + 1, counter);
      handlerType = mdia.handlerType;
      mdhd = mdia.mdhd;
      stsd = mdia.stsd;
      stts = mdia.stts;
      stsz = mdia.stsz;
      stsc = mdia.stsc;
      chunkOffsets = mdia.chunkOffsets;
    }
  }

  return { handlerType, tkhdWidth, tkhdHeight, mdhd, stsd, stts, stsz, stsc, chunkOffsets };
}

function parseMoovPayload(
  moovPayload: Uint8Array,
  bytes: number,
  sha256: string,
  mdatRanges: readonly ByteRange[],
): Mp4ProbeResult {
  const counter = { count: 0 };
  let mvhd: ParsedMvhd | null = null;
  const tracks: ParsedTrack[] = [];

  for (const child of iterBoxesInRange(moovPayload, 0, moovPayload.length, counter)) {
    if (child.type === "mvhd" && mvhd === null) {
      mvhd = parseMvhd(moovPayload, child.payloadStart, child.end);
    } else if (child.type === "trak") {
      tracks.push(parseTrak(moovPayload, child.payloadStart, child.end, 2, counter));
    }
  }

  if (mvhd === null) {
    throw new Mp4ProbeError("missing_mvhd", "MP4 moov container is missing mvhd box");
  }

  if (mdatRanges.length === 0) {
    throw new Mp4ProbeError("missing_mdat", "MP4 is missing non-empty mdat media data box");
  }

  const videoTrack = tracks.find((track) => track.handlerType === "vide") ?? null;
  if (videoTrack === null) {
    throw new Mp4ProbeError("missing_video_track", "MP4 contains no video (vide) track");
  }

  if (!hasValidTrackSampleData(videoTrack, bytes, mdatRanges)) {
    throw new Mp4ProbeError(
      "missing_media_samples",
      "MP4 video track lacks non-empty stsz sample sizes or valid in-bounds mdat chunk offsets",
    );
  }

  const audioTrack =
    tracks.find(
      (track) => track.handlerType === "soun" && hasValidTrackSampleData(track, bytes, mdatRanges),
    ) ?? null;
  const hasAudioTrack = audioTrack !== null;
  const audioCodec = audioTrack?.stsd?.codec;

  let durationSec = 0;
  if (mvhd.timescale > 0 && mvhd.duration > 0) {
    durationSec = mvhd.duration / mvhd.timescale;
  } else if (videoTrack.mdhd && videoTrack.mdhd.timescale > 0 && videoTrack.mdhd.duration > 0) {
    durationSec = videoTrack.mdhd.duration / videoTrack.mdhd.timescale;
  } else if (
    videoTrack.mdhd &&
    videoTrack.mdhd.timescale > 0 &&
    videoTrack.stts &&
    videoTrack.stts.totalDelta > 0
  ) {
    durationSec = videoTrack.stts.totalDelta / videoTrack.mdhd.timescale;
  }
  if (!Number.isFinite(durationSec) || durationSec <= 0) {
    throw new Mp4ProbeError("invalid_duration", "MP4 duration must be a positive finite number");
  }
  const durationMs = Math.round(durationSec * 1000);

  const width =
    videoTrack.tkhdWidth > 0 ? videoTrack.tkhdWidth : (videoTrack.stsd?.visualWidth ?? 0);
  const height =
    videoTrack.tkhdHeight > 0 ? videoTrack.tkhdHeight : (videoTrack.stsd?.visualHeight ?? 0);
  if (!Number.isInteger(width) || width <= 0 || !Number.isInteger(height) || height <= 0) {
    throw new Mp4ProbeError("invalid_dimensions", "MP4 video track lacks positive dimensions");
  }

  const videoCodec = videoTrack.stsd?.codec ?? "";
  if (videoCodec.length === 0) {
    throw new Mp4ProbeError("missing_codec", "MP4 video track lacks codec in stsd box");
  }

  let rawFps = 0;
  if (
    videoTrack.mdhd &&
    videoTrack.mdhd.timescale > 0 &&
    videoTrack.stts &&
    videoTrack.stts.totalSamples > 0 &&
    videoTrack.stts.totalDelta > 0
  ) {
    rawFps =
      (videoTrack.stts.totalSamples * videoTrack.mdhd.timescale) / videoTrack.stts.totalDelta;
  } else if (videoTrack.stts && videoTrack.stts.totalSamples > 0 && durationSec > 0) {
    rawFps = videoTrack.stts.totalSamples / durationSec;
  }
  if (!Number.isFinite(rawFps) || rawFps <= 0) {
    throw new Mp4ProbeError("invalid_fps", "MP4 video track lacks valid frame rate timing in stts");
  }
  const fps = Math.round(rawFps * 1000) / 1000;

  return {
    durationMs,
    durationSec: Math.round(durationSec * 1_000_000) / 1_000_000,
    width,
    height,
    videoCodec,
    ...(audioCodec ? { audioCodec } : {}),
    fps,
    hasAudioTrack,
    bytes,
    sha256,
  };
}

async function readExactFromHandle(
  handle: FileHandle,
  offset: number,
  length: number,
): Promise<Uint8Array> {
  const out = Buffer.allocUnsafe(length);
  let totalRead = 0;
  while (totalRead < length) {
    const { bytesRead } = await handle.read(out, totalRead, length - totalRead, offset + totalRead);
    if (bytesRead === 0) {
      throw new Mp4ProbeError("invalid_box", "Unexpected end of file while reading MP4 box");
    }
    totalRead += bytesRead;
  }
  return out;
}

async function hashFileStreaming(
  filePath: string,
): Promise<{ readonly bytes: number; readonly sha256: string }> {
  const hash = createHash("sha256");
  let bytes = 0;
  for await (const rawChunk of createReadStream(filePath, { highWaterMark: HASH_CHUNK_BYTES })) {
    const chunk = Buffer.isBuffer(rawChunk) ? rawChunk : Buffer.from(rawChunk);
    bytes += chunk.length;
    hash.update(chunk);
  }
  return { bytes, sha256: hash.digest("hex") };
}

export function probeMp4Bytes(bytes: Uint8Array): Mp4ProbeResult {
  if (bytes.byteLength === 0) {
    throw new Mp4ProbeError("empty_input", "MP4 input is empty");
  }
  const counter = { count: 0 };
  const topBoxes = iterBoxesInRange(bytes, 0, bytes.byteLength, counter);
  const firstBox = topBoxes[0];
  if (firstBox?.type !== "ftyp") {
    throw new Mp4ProbeError("missing_ftyp", "MP4 must begin with an ftyp box");
  }
  if (firstBox.end - firstBox.payloadStart > MAX_FTYP_BYTES) {
    throw new Mp4ProbeError("box_too_large", "MP4 ftyp box exceeds size limit");
  }
  validateFtypPayload(bytes, firstBox.payloadStart, firstBox.end);

  const moovBox = topBoxes.find((box) => box.type === "moov");
  if (!moovBox) {
    throw new Mp4ProbeError("missing_moov", "MP4 is missing moov container");
  }
  const moovSize = moovBox.end - moovBox.payloadStart;
  if (moovSize > MAX_MOOV_BYTES) {
    throw new Mp4ProbeError("box_too_large", "MP4 moov container exceeds size limit");
  }
  const mdatRanges: ByteRange[] = [];
  for (const box of topBoxes) {
    if (box.type === "mdat" && box.end > box.payloadStart) {
      mdatRanges.push({ start: box.payloadStart, end: box.end });
    }
  }
  const sha256 = createHash("sha256").update(bytes).digest("hex");
  const moovSlice = bytes.subarray(moovBox.payloadStart, moovBox.end);
  return parseMoovPayload(moovSlice, bytes.byteLength, sha256, mdatRanges);
}

export async function probeMp4File(filePath: string): Promise<Mp4ProbeResult> {
  if (!filePath || /[\0\r\n]/.test(filePath)) {
    throw new Mp4ProbeError("invalid_path", "Invalid MP4 file path");
  }
  const st = await lstat(filePath);
  if (st.isSymbolicLink() || !st.isFile()) {
    throw new Mp4ProbeError("invalid_path", "MP4 path must refer to a regular non-symlink file");
  }
  const fileSize = st.size;
  if (fileSize === 0) {
    throw new Mp4ProbeError("empty_input", "MP4 file is empty");
  }

  let moovPayload: Uint8Array | null = null;
  const mdatRanges: ByteRange[] = [];
  const handle = await open(filePath, "r");
  try {
    let pos = 0;
    let boxIndex = 0;
    while (pos < fileSize) {
      boxIndex += 1;
      if (boxIndex > MAX_BOX_COUNT) {
        throw new Mp4ProbeError("invalid_box", "MP4 top-level box count limit exceeded");
      }
      if (pos + 8 > fileSize) {
        throw new Mp4ProbeError("invalid_box", "Truncated top-level MP4 box header");
      }
      const hdr = await readExactFromHandle(handle, pos, 8);
      const size32 = readUint32BE(hdr, 0);
      const type = readFourCC(hdr, 4);
      let headerSize = 8;
      let boxSize: number;
      if (size32 === 1) {
        if (pos + 16 > fileSize) {
          throw new Mp4ProbeError("invalid_box", "Truncated top-level extended box size");
        }
        const ext = await readExactFromHandle(handle, pos + 8, 8);
        headerSize = 16;
        boxSize = readUint64BESafe(ext, 0);
        if (boxSize < 16) {
          throw new Mp4ProbeError("invalid_box", "Invalid top-level extended box size");
        }
      } else if (size32 === 0) {
        boxSize = fileSize - pos;
      } else {
        if (size32 < 8) {
          throw new Mp4ProbeError("invalid_box", "Invalid top-level box size");
        }
        boxSize = size32;
      }
      const boxEnd = pos + boxSize;
      if (boxEnd > fileSize || boxEnd <= pos) {
        throw new Mp4ProbeError("invalid_box", `Top-level box '${type}' exceeds file length`);
      }

      const payloadLen = boxSize - headerSize;
      if (boxIndex === 1) {
        if (type !== "ftyp") {
          throw new Mp4ProbeError("missing_ftyp", "MP4 file must begin with an ftyp box");
        }
        if (payloadLen > MAX_FTYP_BYTES) {
          throw new Mp4ProbeError("box_too_large", "MP4 ftyp box exceeds size limit");
        }
        const ftypPayload = await readExactFromHandle(handle, pos + headerSize, payloadLen);
        validateFtypPayload(ftypPayload, 0, ftypPayload.length);
      } else if (type === "moov" && moovPayload === null) {
        if (payloadLen > MAX_MOOV_BYTES) {
          throw new Mp4ProbeError("box_too_large", "MP4 moov container exceeds size limit");
        }
        moovPayload = await readExactFromHandle(handle, pos + headerSize, payloadLen);
      } else if (type === "mdat" && payloadLen > 0) {
        mdatRanges.push({ start: pos + headerSize, end: boxEnd });
      }

      pos = boxEnd;
    }
  } finally {
    await handle.close();
  }

  if (moovPayload === null) {
    throw new Mp4ProbeError("missing_moov", "MP4 file is missing moov container");
  }
  if (mdatRanges.length === 0) {
    throw new Mp4ProbeError("missing_mdat", "MP4 file is missing non-empty mdat media data box");
  }

  const { bytes, sha256 } = await hashFileStreaming(filePath);
  return parseMoovPayload(moovPayload, bytes, sha256, mdatRanges);
}

export async function probeMp4(input: string | Uint8Array): Promise<Mp4ProbeResult> {
  if (typeof input === "string") {
    return probeMp4File(input);
  }
  return probeMp4Bytes(input);
}

export function toMediaProbePayload(
  probe: Mp4ProbeResult,
  mediaVaultRef: string,
): MediaProbePayload {
  return MediaProbePayloadSchema.parse({
    mediaVaultRef,
    mediaSha256: probe.sha256,
    durationSec: probe.durationSec,
    width: probe.width,
    height: probe.height,
    videoCodec: probe.videoCodec,
    ...(probe.audioCodec !== undefined ? { audioCodec: probe.audioCodec } : {}),
    fps: probe.fps,
    hasAudioTrack: probe.hasAudioTrack,
  });
}
