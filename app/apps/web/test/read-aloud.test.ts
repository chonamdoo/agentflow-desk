import {
  READ_ALOUD_FULL_MAX_CHARS,
  Settings,
  type SpeechSummaryResponse,
} from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { readAloudText } from "@/lib/voice/read-aloud";

const REPORT = [
  "## Summary",
  "",
  ...Array.from({ length: 20 }, (_, i) => `- Changed \`file${i}.ts\` and verified it works.`),
  "",
  "```ts",
  "const secret = 1;",
  "```",
].join("\n");

const settings = (content: "summary" | "full") =>
  Settings.parse({ voice: { readAloud: { enabled: true, content } } });

function client(reply: SpeechSummaryResponse | Error) {
  const speechSummary = vi.fn(async () => {
    if (reply instanceof Error) throw reply;
    return reply;
  });
  return { speechSummary };
}

describe("readAloudText", () => {
  it("reads the whole stripped message in full mode, without a summary call", async () => {
    const c = client(new Error("unused"));
    const text = await readAloudText(c, settings("full"), REPORT);
    expect(text).toContain("Changed file19.ts and verified it works.");
    expect(text).not.toContain("secret");
    expect(text).not.toContain("#");
    expect(c.speechSummary).not.toHaveBeenCalled();
    const huge = await readAloudText(c, settings("full"), "A sentence here. ".repeat(1_000));
    expect(huge.length).toBeLessThanOrEqual(READ_ALOUD_FULL_MAX_CHARS);
  });
});
