import { deflateSync } from "node:zlib";

function crc32(buf: Buffer): number {
  let crc = 0xffffffff;
  for (const byte of buf) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = (crc & 1) !== 0 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1;
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Buffer): Buffer {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

export function buildSyntheticPng(width = 16, height = 12): Buffer {
  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const stride = 1 + width * 3;
  const raw = Buffer.alloc(stride * height, 0);
  const idat = deflateSync(raw);
  return Buffer.concat([
    sig,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

export function mp4Box(type: string, payload: Buffer): Buffer {
  const header = Buffer.alloc(8);
  header.writeUInt32BE(8 + payload.length, 0);
  header.write(type, 4, 4, "ascii");
  return Buffer.concat([header, payload]);
}

function mp4FullBox(type: string, version: number, flags: number, body: Buffer): Buffer {
  const vf = Buffer.alloc(4);
  vf[0] = version & 0xff;
  vf[1] = (flags >>> 16) & 0xff;
  vf[2] = (flags >>> 8) & 0xff;
  vf[3] = flags & 0xff;
  return mp4Box(type, Buffer.concat([vf, body]));
}

export interface SyntheticMp4Options {
  readonly width?: number;
  readonly height?: number;
  readonly tkhdDimensionsZero?: boolean;
  readonly durationSec?: number;
  readonly fps?: number;
  readonly timescale?: number;
  readonly videoCodec?: string;
  readonly hasAudioTrack?: boolean;
  readonly audioCodec?: string;
  readonly moovAfterMdat?: boolean;
  readonly useV1Boxes?: boolean;
  readonly sttsSampleCount?: number;
  readonly sttsSampleDelta?: number;
  readonly omitMdat?: boolean;
  readonly mdatPayloadBytes?: number;
  readonly videoSampleSize?: number;
  readonly videoSampleCount?: number;
  readonly videoChunkOffset?: number;
  readonly audioSampleSize?: number;
  readonly audioSampleCount?: number;
  readonly audioChunkOffset?: number;
}

function buildMvhd(timescale: number, durationTicks: number, v1: boolean): Buffer {
  if (!v1) {
    const body = Buffer.alloc(96);
    body.writeUInt32BE(timescale, 8);
    body.writeUInt32BE(durationTicks, 12);
    return mp4FullBox("mvhd", 0, 0, body);
  }
  const body = Buffer.alloc(108);
  body.writeUInt32BE(timescale, 16);
  body.writeBigUInt64BE(BigInt(durationTicks), 20);
  return mp4FullBox("mvhd", 1, 0, body);
}

function buildTkhd(trackId: number, width: number, height: number, v1: boolean): Buffer {
  if (!v1) {
    const body = Buffer.alloc(80);
    body.writeUInt32BE(trackId, 8);
    body.writeUInt32BE((width << 16) >>> 0, 72);
    body.writeUInt32BE((height << 16) >>> 0, 76);
    return mp4FullBox("tkhd", 0, 3, body);
  }
  const body = Buffer.alloc(92);
  body.writeUInt32BE(trackId, 16);
  body.writeUInt32BE((width << 16) >>> 0, 84);
  body.writeUInt32BE((height << 16) >>> 0, 88);
  return mp4FullBox("tkhd", 1, 3, body);
}

function buildMdhd(timescale: number, durationTicks: number, v1: boolean): Buffer {
  if (!v1) {
    const body = Buffer.alloc(20);
    body.writeUInt32BE(timescale, 8);
    body.writeUInt32BE(durationTicks, 12);
    return mp4FullBox("mdhd", 0, 0, body);
  }
  const body = Buffer.alloc(32);
  body.writeUInt32BE(timescale, 16);
  body.writeBigUInt64BE(BigInt(durationTicks), 20);
  return mp4FullBox("mdhd", 1, 0, body);
}

function buildHdlr(handlerType: string): Buffer {
  const body = Buffer.alloc(24);
  body.write(handlerType, 4, 4, "ascii");
  return mp4FullBox("hdlr", 0, 0, body);
}

function buildVisualStsd(codec: string, width: number, height: number): Buffer {
  const entry = Buffer.alloc(78);
  entry.writeUInt32BE(entry.length, 0);
  entry.write(codec.padEnd(4, " ").slice(0, 4), 4, 4, "ascii");
  entry.writeUInt16BE(1, 14);
  entry.writeUInt16BE(width, 32);
  entry.writeUInt16BE(height, 34);

  const count = Buffer.alloc(4);
  count.writeUInt32BE(1, 0);
  return mp4FullBox("stsd", 0, 0, Buffer.concat([count, entry]));
}

function buildAudioStsd(codec: string): Buffer {
  const entry = Buffer.alloc(36);
  entry.writeUInt32BE(entry.length, 0);
  entry.write(codec.padEnd(4, " ").slice(0, 4), 4, 4, "ascii");
  entry.writeUInt16BE(1, 14);

  const count = Buffer.alloc(4);
  count.writeUInt32BE(1, 0);
  return mp4FullBox("stsd", 0, 0, Buffer.concat([count, entry]));
}

function buildStts(sampleCount: number, sampleDelta: number): Buffer {
  const body = Buffer.alloc(12);
  body.writeUInt32BE(1, 0);
  body.writeUInt32BE(sampleCount, 4);
  body.writeUInt32BE(sampleDelta, 8);
  return mp4FullBox("stts", 0, 0, body);
}

function buildStsz(sampleSize: number, sampleCount: number): Buffer {
  const body = Buffer.alloc(8);
  body.writeUInt32BE(sampleSize, 0);
  body.writeUInt32BE(sampleCount, 4);
  return mp4FullBox("stsz", 0, 0, body);
}

function buildStsc(samplesPerChunk: number): Buffer {
  if (samplesPerChunk <= 0) {
    const empty = Buffer.alloc(4);
    empty.writeUInt32BE(0, 0);
    return mp4FullBox("stsc", 0, 0, empty);
  }
  const body = Buffer.alloc(16);
  body.writeUInt32BE(1, 0);
  body.writeUInt32BE(1, 4);
  body.writeUInt32BE(samplesPerChunk, 8);
  body.writeUInt32BE(1, 12);
  return mp4FullBox("stsc", 0, 0, body);
}

function buildStco(chunkOffsets: readonly number[]): Buffer {
  const body = Buffer.alloc(4 + chunkOffsets.length * 4);
  body.writeUInt32BE(chunkOffsets.length, 0);
  for (let i = 0; i < chunkOffsets.length; i += 1) {
    body.writeUInt32BE((chunkOffsets[i] ?? 0) >>> 0, 4 + i * 4);
  }
  return mp4FullBox("stco", 0, 0, body);
}

export function buildSyntheticJpeg(width = 64, height = 48, app1PaddingBytes = 0): Buffer {
  const segments: Buffer[] = [Buffer.from([0xff, 0xd8])];
  if (app1PaddingBytes > 0) {
    const app1Payload = Buffer.alloc(app1PaddingBytes, 0x45);
    const app1Header = Buffer.alloc(4);
    app1Header[0] = 0xff;
    app1Header[1] = 0xe1;
    app1Header.writeUInt16BE(app1PaddingBytes + 2, 2);
    segments.push(app1Header, app1Payload);
  }
  const sof0 = Buffer.alloc(13);
  sof0[0] = 0xff;
  sof0[1] = 0xc0;
  sof0.writeUInt16BE(11, 2);
  sof0[4] = 8;
  sof0.writeUInt16BE(height, 5);
  sof0.writeUInt16BE(width, 7);
  sof0[9] = 1;
  sof0[10] = 1;
  sof0[11] = 0x11;
  sof0[12] = 0;
  segments.push(sof0, Buffer.from([0xff, 0xd9]));
  return Buffer.concat(segments);
}

export function buildSyntheticWebp(
  width = 64,
  height = 48,
  variant: "vp8" | "vp8l" | "vp8x" = "vp8x",
): Buffer {
  let chunk: Buffer;
  if (variant === "vp8") {
    const payload = Buffer.alloc(10);
    payload[0] = 0x10;
    payload[1] = 0x00;
    payload[2] = 0x00;
    payload[3] = 0x9d;
    payload[4] = 0x01;
    payload[5] = 0x2a;
    payload.writeUInt16LE(width & 0x3fff, 6);
    payload.writeUInt16LE(height & 0x3fff, 8);
    const hdr = Buffer.alloc(8);
    hdr.write("VP8 ", 0, 4, "ascii");
    hdr.writeUInt32LE(payload.length, 4);
    chunk = Buffer.concat([hdr, payload]);
  } else if (variant === "vp8l") {
    const payload = Buffer.alloc(5);
    payload[0] = 0x2f;
    const packed = ((width - 1) & 0x3fff) | (((height - 1) & 0x3fff) << 14);
    payload.writeUInt32LE(packed >>> 0, 1);
    const hdr = Buffer.alloc(8);
    hdr.write("VP8L", 0, 4, "ascii");
    hdr.writeUInt32LE(payload.length, 4);
    chunk = Buffer.concat([hdr, payload, Buffer.from([0x00])]);
  } else {
    const payload = Buffer.alloc(10);
    const wMinus1 = width - 1;
    const hMinus1 = height - 1;
    payload[4] = wMinus1 & 0xff;
    payload[5] = (wMinus1 >>> 8) & 0xff;
    payload[6] = (wMinus1 >>> 16) & 0xff;
    payload[7] = hMinus1 & 0xff;
    payload[8] = (hMinus1 >>> 8) & 0xff;
    payload[9] = (hMinus1 >>> 16) & 0xff;
    const hdr = Buffer.alloc(8);
    hdr.write("VP8X", 0, 4, "ascii");
    hdr.writeUInt32LE(payload.length, 4);
    chunk = Buffer.concat([hdr, payload]);
  }
  const riff = Buffer.alloc(12);
  riff.write("RIFF", 0, 4, "ascii");
  riff.writeUInt32LE(4 + chunk.length, 4);
  riff.write("WEBP", 8, 4, "ascii");
  return Buffer.concat([riff, chunk]);
}

export function buildSyntheticMp4(opts: SyntheticMp4Options = {}): Buffer {
  const width = opts.width ?? 1280;
  const height = opts.height ?? 720;
  const durationSec = opts.durationSec ?? 5;
  const fps = opts.fps ?? 30;
  const timescale = opts.timescale ?? 30_000;
  const videoCodec = opts.videoCodec ?? "avc1";
  const hasAudioTrack = opts.hasAudioTrack ?? true;
  const audioCodec = opts.audioCodec ?? "mp4a";
  const v1 = opts.useV1Boxes ?? false;

  const movieTimescale = 1000;
  const movieDuration = Math.round(durationSec * movieTimescale);
  const trackDuration = Math.round(durationSec * timescale);
  const sampleCount = opts.sttsSampleCount ?? Math.max(1, Math.round(durationSec * fps));
  const sampleDelta = opts.sttsSampleDelta ?? Math.max(1, Math.round(timescale / fps));
  const videoSampleSize = opts.videoSampleSize ?? 16;
  const videoSampleCount = opts.videoSampleCount ?? sampleCount;
  const audioSampleSize = opts.audioSampleSize ?? 16;
  const audioSampleCount = opts.audioSampleCount ?? Math.max(1, Math.round(durationSec * 47));
  const videoPayloadBytes = videoSampleSize * videoSampleCount;
  const audioPayloadBytes = hasAudioTrack ? audioSampleSize * audioSampleCount : 0;
  const mdatPayloadBytes =
    opts.mdatPayloadBytes ?? Math.max(256, videoPayloadBytes + audioPayloadBytes);

  const ftypPayload = Buffer.alloc(16);
  ftypPayload.write("isom", 0, 4, "ascii");
  ftypPayload.writeUInt32BE(512, 4);
  ftypPayload.write("isom", 8, 4, "ascii");
  ftypPayload.write("mp41", 12, 4, "ascii");
  const ftyp = mp4Box("ftyp", ftypPayload);

  const buildMoov = (defaultChunkOffset: number): Buffer => {
    const videoChunkOffset = opts.videoChunkOffset ?? defaultChunkOffset;
    const videoStbl = mp4Box(
      "stbl",
      Buffer.concat([
        buildVisualStsd(videoCodec, width, height),
        buildStts(sampleCount, sampleDelta),
        buildStsz(videoSampleSize, videoSampleCount),
        buildStsc(videoSampleCount),
        buildStco(videoSampleCount > 0 ? [videoChunkOffset] : []),
      ]),
    );
    const videoMinf = mp4Box("minf", videoStbl);
    const videoMdia = mp4Box(
      "mdia",
      Buffer.concat([buildMdhd(timescale, trackDuration, v1), buildHdlr("vide"), videoMinf]),
    );
    const videoTrak = mp4Box(
      "trak",
      Buffer.concat([
        buildTkhd(1, opts.tkhdDimensionsZero ? 0 : width, opts.tkhdDimensionsZero ? 0 : height, v1),
        videoMdia,
      ]),
    );

    const moovChildren: Buffer[] = [buildMvhd(movieTimescale, movieDuration, v1), videoTrak];

    if (hasAudioTrack) {
      const audioTimescale = 48_000;
      const audioChunkOffset = opts.audioChunkOffset ?? defaultChunkOffset + videoPayloadBytes;
      const audioStbl = mp4Box(
        "stbl",
        Buffer.concat([
          buildAudioStsd(audioCodec),
          buildStts(audioSampleCount, 1024),
          buildStsz(audioSampleSize, audioSampleCount),
          buildStsc(audioSampleCount),
          buildStco(audioSampleCount > 0 ? [audioChunkOffset] : []),
        ]),
      );
      const audioMinf = mp4Box("minf", audioStbl);
      const audioMdia = mp4Box(
        "mdia",
        Buffer.concat([
          buildMdhd(audioTimescale, Math.round(durationSec * audioTimescale), v1),
          buildHdlr("soun"),
          audioMinf,
        ]),
      );
      const audioTrak = mp4Box("trak", Buffer.concat([buildTkhd(2, 0, 0, v1), audioMdia]));
      moovChildren.push(audioTrak);
    }

    return mp4Box("moov", Buffer.concat(moovChildren));
  };

  if (opts.omitMdat) {
    return Buffer.concat([ftyp, buildMoov(ftyp.length)]);
  }

  const mdat = mp4Box("mdat", Buffer.alloc(mdatPayloadBytes, 0xaa));
  if (opts.moovAfterMdat) {
    const mdatPayloadStart = ftyp.length + 8;
    const moov = buildMoov(mdatPayloadStart);
    return Buffer.concat([ftyp, mdat, moov]);
  }

  const placeholderMoov = buildMoov(0);
  const mdatPayloadStart = ftyp.length + placeholderMoov.length + 8;
  const moov = buildMoov(mdatPayloadStart);
  return Buffer.concat([ftyp, moov, mdat]);
}
