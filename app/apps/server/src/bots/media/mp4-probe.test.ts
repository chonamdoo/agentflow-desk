import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { MediaProbePayloadSchema } from "../receipts/receipt-validators";
import { buildSyntheticMp4, buildSyntheticPng, mp4Box } from "./fixtures/synthetic-media";
import {
  Mp4ProbeError,
  probeMp4,
  probeMp4Bytes,
  probeMp4File,
  toMediaProbePayload,
} from "./mp4-probe";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "af-mp4-probe-test-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("mp4-probe", () => {
  it("parses valid synthetic MP4 with video and audio tracks from bytes and file path", async () => {
    const mp4 = buildSyntheticMp4({
      width: 1920,
      height: 1080,
      durationSec: 5,
      fps: 30,
      videoCodec: "avc1",
      hasAudioTrack: true,
      audioCodec: "mp4a",
    });
    const expectedSha = createHash("sha256").update(mp4).digest("hex");

    const fromBytes = probeMp4Bytes(mp4);
    expect(fromBytes).toEqual({
      durationMs: 5000,
      durationSec: 5,
      width: 1920,
      height: 1080,
      videoCodec: "avc1",
      audioCodec: "mp4a",
      fps: 30,
      hasAudioTrack: true,
      bytes: mp4.byteLength,
      sha256: expectedSha,
    });

    const dir = createTempDir();
    const filePath = join(dir, "clip.mp4");
    writeFileSync(filePath, mp4);

    const fromFile = await probeMp4File(filePath);
    expect(fromFile).toEqual(fromBytes);

    const viaUnified = await probeMp4(filePath);
    expect(viaUnified).toEqual(fromBytes);

    const payload = toMediaProbePayload(fromFile, `sha256:${expectedSha}`);
    expect(MediaProbePayloadSchema.parse(payload)).toEqual({
      mediaVaultRef: `sha256:${expectedSha}`,
      mediaSha256: expectedSha,
      durationSec: 5,
      width: 1920,
      height: 1080,
      videoCodec: "avc1",
      audioCodec: "mp4a",
      fps: 30,
      hasAudioTrack: true,
    });
  });

  it("parses silent MP4 without audio track cleanly", async () => {
    const mp4 = buildSyntheticMp4({
      width: 1280,
      height: 720,
      durationSec: 4,
      fps: 24,
      timescale: 24_000,
      videoCodec: "hvc1",
      hasAudioTrack: false,
    });

    const probed = await probeMp4(mp4);
    expect(probed.hasAudioTrack).toBe(false);
    expect(probed.audioCodec).toBeUndefined();
    expect(probed.videoCodec).toBe("hvc1");
    expect(probed.width).toBe(1280);
    expect(probed.height).toBe(720);
    expect(probed.fps).toBe(24);
    expect(probed.durationMs).toBe(4000);
    expect(probed.durationSec).toBe(4);
  });

  it("supports moov placed after mdat, v1 64-bit boxes, non-integer fps, and stsd dimension fallback", async () => {
    const mp4 = buildSyntheticMp4({
      width: 854,
      height: 480,
      tkhdDimensionsZero: true,
      durationSec: 10,
      timescale: 30_000,
      sttsSampleCount: 300,
      sttsSampleDelta: 1001,
      videoCodec: "av01",
      hasAudioTrack: true,
      audioCodec: "Opus",
      moovAfterMdat: true,
      useV1Boxes: true,
    });

    const dir = createTempDir();
    const filePath = join(dir, "trailing-moov.mp4");
    writeFileSync(filePath, mp4);

    const probed = await probeMp4(filePath);
    expect(probed.width).toBe(854);
    expect(probed.height).toBe(480);
    expect(probed.videoCodec).toBe("av01");
    expect(probed.audioCodec).toBe("Opus");
    expect(probed.hasAudioTrack).toBe(true);
    expect(probed.fps).toBeCloseTo(29.97, 2);
    expect(probed.durationSec).toBe(10);
  });

  it("rejects empty, non-MP4, truncated, and missing-moov inputs cleanly", async () => {
    expect(() => probeMp4Bytes(new Uint8Array(0))).toThrowError(Mp4ProbeError);
    try {
      probeMp4Bytes(new Uint8Array(0));
    } catch (err) {
      expect(err).toBeInstanceOf(Mp4ProbeError);
      expect((err as Mp4ProbeError).code).toBe("empty_input");
    }

    const png = buildSyntheticPng(8, 8);
    expect(() => probeMp4Bytes(png)).toThrowError(Mp4ProbeError);

    const ftypOnly = mp4Box("ftyp", Buffer.from("isom\x00\x00\x02\x00isom", "latin1"));
    try {
      probeMp4Bytes(ftypOnly);
      expect.unreachable("Expected missing_moov error");
    } catch (err) {
      expect(err).toBeInstanceOf(Mp4ProbeError);
      expect((err as Mp4ProbeError).code).toBe("missing_moov");
    }

    const valid = buildSyntheticMp4();
    const truncated = valid.subarray(0, valid.byteLength - 20);
    try {
      probeMp4Bytes(truncated);
      expect.unreachable("Expected invalid_box error");
    } catch (err) {
      expect(err).toBeInstanceOf(Mp4ProbeError);
      expect((err as Mp4ProbeError).code).toBe("invalid_box");
    }

    const ftypPlusEmptyMoov = Buffer.concat([ftypOnly, mp4Box("moov", Buffer.alloc(0))]);
    try {
      probeMp4Bytes(ftypPlusEmptyMoov);
      expect.unreachable("Expected missing_mvhd error");
    } catch (err) {
      expect(err).toBeInstanceOf(Mp4ProbeError);
      expect((err as Mp4ProbeError).code).toBe("missing_mvhd");
    }
  });

  it("rejects symlinks when probing from file path", async () => {
    const dir = createTempDir();
    const realFile = join(dir, "real.mp4");
    const linkFile = join(dir, "link.mp4");
    writeFileSync(realFile, buildSyntheticMp4());
    symlinkSync(realFile, linkFile);

    await expect(probeMp4File(linkFile)).rejects.toMatchObject({
      name: "Mp4ProbeError",
      code: "invalid_path",
    });
  });

  it("rejects header-only MP4 without mdat or with empty mdat in both bytes and file paths", async () => {
    const headerOnly = buildSyntheticMp4({ omitMdat: true });
    expect(() => probeMp4Bytes(headerOnly)).toThrowError(Mp4ProbeError);
    try {
      probeMp4Bytes(headerOnly);
    } catch (err) {
      expect((err as Mp4ProbeError).code).toBe("missing_mdat");
    }

    const emptyMdat = buildSyntheticMp4({ mdatPayloadBytes: 0 });
    try {
      probeMp4Bytes(emptyMdat);
      expect.unreachable("Expected missing_mdat for empty mdat");
    } catch (err) {
      expect((err as Mp4ProbeError).code).toBe("missing_mdat");
    }

    const dir = createTempDir();
    const filePath = join(dir, "header-only.mp4");
    writeFileSync(filePath, headerOnly);
    await expect(probeMp4File(filePath)).rejects.toMatchObject({
      name: "Mp4ProbeError",
      code: "missing_mdat",
    });
  });

  it("treats soun track with zero samples as hasAudioTrack=false and rejects out-of-bounds video chunk offsets", async () => {
    const emptyAudioMp4 = buildSyntheticMp4({
      hasAudioTrack: true,
      audioSampleCount: 0,
    });
    const probed = probeMp4Bytes(emptyAudioMp4);
    expect(probed.hasAudioTrack).toBe(false);
    expect(probed.audioCodec).toBeUndefined();

    const dir = createTempDir();
    const filePath = join(dir, "empty-audio.mp4");
    writeFileSync(filePath, emptyAudioMp4);
    const probedFile = await probeMp4File(filePath);
    expect(probedFile.hasAudioTrack).toBe(false);
    expect(probedFile.audioCodec).toBeUndefined();

    const badOffsetMp4 = buildSyntheticMp4({
      videoChunkOffset: 999_999,
    });
    try {
      probeMp4Bytes(badOffsetMp4);
      expect.unreachable("Expected missing_media_samples for out-of-bounds chunk offset");
    } catch (err) {
      expect((err as Mp4ProbeError).code).toBe("missing_media_samples");
    }

    const zeroSampleSizeMp4 = buildSyntheticMp4({
      videoSampleSize: 0,
      videoSampleCount: 0,
    });
    try {
      probeMp4Bytes(zeroSampleSizeMp4);
      expect.unreachable("Expected missing_media_samples for empty video stsz");
    } catch (err) {
      expect((err as Mp4ProbeError).code).toBe("missing_media_samples");
    }
  });

  it("rejects MP4 with 1-byte mdat and 16-byte video samples in both bytes and file paths, and rejects truncated audio samples", async () => {
    const oneByteMdat = buildSyntheticMp4({
      mdatPayloadBytes: 1,
      videoSampleSize: 16,
      videoSampleCount: 1,
      hasAudioTrack: false,
    });
    try {
      probeMp4Bytes(oneByteMdat);
      expect.unreachable("Expected missing_media_samples for 1-byte mdat with 16-byte sample");
    } catch (err) {
      expect(err).toBeInstanceOf(Mp4ProbeError);
      expect((err as Mp4ProbeError).code).toBe("missing_media_samples");
    }

    const dir = createTempDir();
    const filePath = join(dir, "one-byte-mdat.mp4");
    writeFileSync(filePath, oneByteMdat);
    await expect(probeMp4File(filePath)).rejects.toMatchObject({
      name: "Mp4ProbeError",
      code: "missing_media_samples",
    });

    const truncatedAudioMp4 = buildSyntheticMp4({
      videoSampleSize: 16,
      videoSampleCount: 2,
      hasAudioTrack: true,
      audioSampleSize: 16,
      audioSampleCount: 2,
      mdatPayloadBytes: 40,
    });
    const probedTruncatedAudio = probeMp4Bytes(truncatedAudioMp4);
    expect(probedTruncatedAudio.hasAudioTrack).toBe(false);
    expect(probedTruncatedAudio.audioCodec).toBeUndefined();
  });
});
