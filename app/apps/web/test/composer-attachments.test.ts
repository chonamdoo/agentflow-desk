import {
  Attachment,
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENTS_PER_MESSAGE,
  MAX_TOTAL_ATTACHMENT_BYTES,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { filesToAttachments, toInputAttachments } from "@/components/composer/attachments";

describe("composer file attachments", () => {
  it("reads a file's bytes and sends them, with its name as the path", async () => {
    const pdf = new File(["%PDF-1.4"], "отчёт.pdf", { type: "application/pdf" });
    const untyped = new File(["a,b"], "data.csv");
    const { attachments, tooLarge } = await filesToAttachments([pdf, untyped]);
    expect(tooLarge).toEqual([]);
    const input = toInputAttachments(attachments);
    expect(input).toEqual([
      {
        type: "file",
        path: "отчёт.pdf",
        name: "отчёт.pdf",
        mediaType: "application/pdf",
        source: { type: "base64", data: btoa("%PDF-1.4") },
      },
      {
        type: "file",
        path: "data.csv",
        name: "data.csv",
        source: { type: "base64", data: btoa("a,b") },
      },
    ]);
    for (const a of input) expect(Attachment.safeParse(a).success).toBe(true);
  });

  it("enforces 8 MB single file, 12 MB total, 4-file max, and rejects 0-byte files", async () => {
    const big = new File(["x"], "video.mov");
    Object.defineProperty(big, "size", { value: MAX_ATTACHMENT_BYTES + 1 });
    const empty = new File([], "empty.txt", { type: "text/plain" });
    const small = new File(["ok"], "ok.txt", { type: "text/plain" });
    const { attachments, tooLarge, errors, issues } = await filesToAttachments([big, empty, small]);
    expect(tooLarge).toEqual(["video.mov"]);
    expect(errors.some((e) => e.includes("0바이트"))).toBe(true);
    expect(issues.map((i) => i.code)).toEqual(["too_large", "empty_file"]);
    expect(attachments.map((a) => a.name)).toEqual(["ok.txt"]);

    const fiveFiles = Array.from(
      { length: MAX_ATTACHMENTS_PER_MESSAGE + 1 },
      (_, idx) => new File(["a"], `f${idx}.txt`, { type: "text/plain" }),
    );
    const countRes = await filesToAttachments(fiveFiles);
    expect(countRes.attachments).toHaveLength(MAX_ATTACHMENTS_PER_MESSAGE);
    expect(countRes.issues.map((i) => i.code)).toEqual(["max_count"]);
    expect(countRes.errors.some((e) => e.includes("최대 4개"))).toBe(true);

    const sevenMbA = new File(["a"], "a.bin");
    Object.defineProperty(sevenMbA, "size", { value: 7 * 1024 * 1024 });
    const sevenMbB = new File(["b"], "b.bin");
    Object.defineProperty(sevenMbB, "size", { value: 7 * 1024 * 1024 });
    expect(7 * 1024 * 1024 * 2).toBeGreaterThan(MAX_TOTAL_ATTACHMENT_BYTES);
    const totalRes = await filesToAttachments([sevenMbA, sevenMbB]);
    expect(totalRes.attachments.map((a) => a.name)).toEqual(["a.bin"]);
    expect(totalRes.issues.map((i) => i.code)).toEqual(["total_too_large"]);
    expect(totalRes.errors.some((e) => e.includes("12 MB"))).toBe(true);
  });

  it("supports .mp4, .mov, and .webm video attachments with MIME fallback and 8 MB limit", async () => {
    const mp4Typed = new File(["\x00\x00\x00\x18ftypmp42"], "demo.mp4", { type: "video/mp4" });
    const mp4Untyped = new File(["\x00\x00\x00\x18ftypisom"], "clip.mp4");
    const movUntyped = new File(["\x00\x00\x00\x14ftypqt  "], "screen.mov");
    const webmOctet = new File(["\x1a\x45\xdf\xa3"], "walkthrough.webm", {
      type: "application/octet-stream",
    });

    const { attachments, tooLarge, errors } = await filesToAttachments([
      mp4Typed,
      mp4Untyped,
      movUntyped,
      webmOctet,
    ]);
    expect(tooLarge).toEqual([]);
    expect(errors).toEqual([]);

    const input = toInputAttachments(attachments);
    expect(input.map((a) => (a.type === "file" ? [a.name, a.mediaType] : []))).toEqual([
      ["demo.mp4", "video/mp4"],
      ["clip.mp4", "video/mp4"],
      ["screen.mov", "video/quicktime"],
      ["walkthrough.webm", "video/webm"],
    ]);
    for (const item of input) expect(Attachment.safeParse(item).success).toBe(true);

    const oversizedMp4 = new File(["x"], "huge.mp4", { type: "video/mp4" });
    Object.defineProperty(oversizedMp4, "size", { value: MAX_ATTACHMENT_BYTES + 1 });
    const overRes = await filesToAttachments([oversizedMp4]);
    expect(overRes.attachments).toEqual([]);
    expect(overRes.tooLarge).toEqual(["huge.mp4"]);
  });

  it("normalizes .ts video/mp2t to text/typescript and infers standard audio, office, archive, image, and code MIMEs", async () => {
    const batch1 = await filesToAttachments([
      new File(["export const x = 1;"], "index.ts", { type: "video/mp2t" }),
      new File(["ID3"], "memo.mp3"),
      new File(["PK\x03\x04"], "proposal.docx", { type: "application/octet-stream" }),
      new File(["PK\x03\x04"], "bundle.zip"),
    ]);
    expect(batch1.errors).toEqual([]);
    expect(
      toInputAttachments(batch1.attachments).map((a) =>
        a.type === "file" ? [a.name, a.mediaType] : [],
      ),
    ).toEqual([
      ["index.ts", "text/typescript"],
      ["memo.mp3", "audio/mpeg"],
      ["proposal.docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"],
      ["bundle.zip", "application/zip"],
    ]);

    const batch2 = await filesToAttachments([
      new File(["fn main() {}"], "main.rs"),
      new File(["<svg/>"], "icon.svg"),
      new File(["ftypheic"], "photo.heic"),
      new File(["BM"], "bitmap.bmp"),
    ]);
    expect(batch2.errors).toEqual([]);
    expect(
      toInputAttachments(batch2.attachments).map((a) =>
        a.type === "file" ? [a.name, a.mediaType] : [],
      ),
    ).toEqual([
      ["main.rs", "text/x-rust"],
      ["icon.svg", "image/svg+xml"],
      ["photo.heic", "image/heic"],
      ["bitmap.bmp", "image/bmp"],
    ]);
  });
});
