import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { UserInput } from "@codeden/contracts";
import { omittedNonUtf8Placeholder, stripHiddenDocumentText } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createAttachmentFixture, owner } from "./support/attachments";

describe("T3-P1-4 attachment hidden-text sanitization and binary NUL isolation", () => {
  let fixture: ReturnType<typeof createAttachmentFixture>;

  beforeEach(() => {
    fixture = createAttachmentFixture();
  });

  afterEach(async () => {
    await fixture.close();
  });

  it("strips hidden Unicode tag smuggling and bidi override controls while keeping normal UTF-8 intact", () => {
    const hiddenTag = String.fromCodePoint(
      0xe0001,
      0xe0049,
      0xe0047,
      0xe004e,
      0xe004f,
      0xe0052,
      0xe0045,
    );
    const inputText = `Summary: 안녕하세요\u202Ehidden\u2066${hiddenTag} end\n`;
    expect(stripHiddenDocumentText(inputText)).toBe("Summary: 안녕하세요hidden end\n");

    const input: UserInput = {
      text: "Read doc",
      attachments: [
        {
          type: "file",
          path: "notes.md",
          name: "notes.md",
          mediaType: "text/markdown",
          source: { type: "base64", data: Buffer.from(inputText, "utf8").toString("base64") },
        },
      ],
    };
    const stored = fixture.artifacts.externalizeAttachments(input, owner);
    const resolved = fixture.artifacts.resolveAttachments(stored, owner);
    expect(resolved.attachments).toHaveLength(1);
    const att = resolved.attachments[0];
    if (att?.type !== "file") throw new Error("expected file attachment");
    expect(readFileSync(att.path, "utf8")).toBe("Summary: 안녕하세요hidden end\n");
  });

  it("isolates NUL-corrupted text attachments without poisoning subsequent turns and keeps binary PNGs intact", () => {
    const nulText = Buffer.from([0x61, 0x62, 0x00, 0x63, 0x0a]);
    const input: UserInput = {
      text: "Check disguised binary",
      attachments: [
        {
          type: "file",
          path: "corrupt.txt",
          name: "corrupt.txt",
          mediaType: "text/plain",
          source: { type: "base64", data: nulText.toString("base64") },
        },
      ],
    };
    const stored = fixture.artifacts.externalizeAttachments(input, owner);
    const resolved = fixture.artifacts.resolveAttachments(stored, owner);
    expect(resolved.attachments).toEqual([]);
    expect(resolved.text).toContain(omittedNonUtf8Placeholder("corrupt.txt"));

    const localNul = join(fixture.dir, "local-corrupt.csv");
    writeFileSync(localNul, nulText);
    const localResolved = fixture.artifacts.resolveAttachments(
      {
        text: "Local corrupt",
        attachments: [
          { type: "file", path: localNul, name: "local-corrupt.csv", mediaType: "text/csv" },
        ],
      },
      owner,
    );
    expect(localResolved.attachments).toEqual([]);
    expect(localResolved.text).toContain(omittedNonUtf8Placeholder("local-corrupt.csv"));

    const pngHeader = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00]);
    const imgStored = fixture.artifacts.externalizeAttachments(
      {
        text: "Screenshot",
        attachments: [
          {
            type: "image",
            name: "shot.png",
            mediaType: "image/png",
            source: { type: "base64", data: pngHeader.toString("base64") },
          },
        ],
      },
      owner,
    );
    const imgResolved = fixture.artifacts.resolveAttachments(imgStored, owner);
    expect(imgResolved.attachments).toHaveLength(1);
    expect(imgResolved.attachments[0]?.type).toBe("image");
  });
});
