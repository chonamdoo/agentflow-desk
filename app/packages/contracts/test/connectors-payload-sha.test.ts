import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { buildOutboundSendPreview, computeOutboundSendPayloadSha256 } from "../src/connectors";

const sourceDir = join(import.meta.dirname, "../src");

describe("outbound send payload sha256", () => {
  it("keeps the digest of a minimal preview", () => {
    expect(
      buildOutboundSendPreview({
        connectorId: "conn-1",
        kind: "slack",
        accountLabel: "workspace",
        recipientsOrTarget: ["#general"],
        bodyPreview: "hello",
        attachmentCount: 0,
        attachmentSha256s: [],
      }).payloadSha256,
    ).toBe("4e0f215667f989e07f28e1e50e5822d0eee5d9a856557de262b8b9170e76e468");
  });

  it("keeps the digest of a multi-block non-ASCII preview with every optional field", () => {
    expect(
      computeOutboundSendPayloadSha256({
        connectorId: "conn-2",
        kind: "gmail",
        accountLabel: "계정 🙂",
        recipientsOrTarget: ["a@example.invalid", "b@example.invalid"],
        subject: "제목",
        bodyPreview: "긴 본문 é \u{1F600}\n".repeat(40),
        attachmentCount: 2,
        attachmentSha256s: ["a".repeat(64), "b".repeat(64)],
        threadId: "thread-9",
      }),
    ).toBe("dfae520115b2c38bc351b547373474204b119789e756776e9d9260b750c826ba");
  });
});

describe("browser-loaded contracts source", () => {
  it("imports no Node builtin module", () => {
    const offenders = readdirSync(sourceDir, { recursive: true, encoding: "utf8" })
      .filter((file) => file.endsWith(".ts"))
      .filter((file) =>
        /(?:from\s+|import\(\s*|import\s+)["']node:/.test(
          readFileSync(join(sourceDir, file), "utf8"),
        ),
      );
    expect(offenders).toEqual([]);
  });
});
