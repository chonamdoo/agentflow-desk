import { describe, expect, it } from "vitest";
import { Attachment } from "../src";

describe("file attachments", () => {
  it("refuses a file source that is a path, or bytes that are not base64", () => {
    const file = { type: "file", path: "a.txt" };
    expect(
      Attachment.safeParse({ ...file, source: { type: "path", path: "/etc/passwd" } }).success,
    ).toBe(false);
    expect(Attachment.safeParse({ ...file, source: { type: "base64", data: "%%" } }).success).toBe(
      false,
    );
  });
});
