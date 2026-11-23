import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import type { UserInput } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { promptBlocks } from "../src/acp/items";
import { toSdkUserMessage } from "../src/claude/options";
import { toCodexInput } from "../src/codex/config";
import { userInputFromCodex } from "../src/codex/items";
import { toPromptBody } from "../src/opencode/config";

const path = resolve("home", "artifacts", "orchestrator-session", "a1.md");
const uri = pathToFileURL(path).href;
const file = { type: "file", path, name: "notes.md", mediaType: "text/markdown" } as const;
const input: UserInput = {
  text: "Read these notes",
  attachments: [
    { ...file, source: { type: "path", path } },
    { type: "file", path: join("docs", "README.md"), name: "README.md" },
  ],
};

describe("uploaded provider file attachments", () => {
  it("sends the resolved path to Claude and Codex alongside workspace references", () => {
    const mention = input.attachments[1];
    if (mention?.type !== "file") throw new Error("expected a workspace mention");
    expect(toSdkUserMessage(input).message.content).toBe(
      `Read these notes\n\nAttached files:\n- ${path}\n- ${mention.path}`,
    );
    const codex = toCodexInput(input);
    expect(codex.slice(1)).toEqual([
      { type: "mention", name: "notes.md", path },
      { type: "text", text: `Attached file: ${path}`, text_elements: [] },
      { type: "mention", name: "README.md", path: mention.path },
    ]);
    expect(userInputFromCodex(codex)).toEqual({
      text: input.text,
      attachments: [{ type: "file", path, name: "notes.md" }, mention],
    });
  });

  it("sends the resolved file URI to OpenCode and ACP", () => {
    expect(toPromptBody(input).files?.[0]).toEqual({ name: "notes.md", uri });
    expect(promptBlocks(input, false)[1]).toEqual({
      type: "resource_link",
      name: "notes.md",
      mimeType: "text/markdown",
      uri,
    });
  });

  it.each([
    ["Claude", toSdkUserMessage],
    ["Codex", toCodexInput],
    ["OpenCode", toPromptBody],
    ["ACP", (value: UserInput) => promptBlocks(value, false)],
  ] as const)("rejects unresolved uploaded artifacts for %s", (_provider, format) => {
    expect(() =>
      format({
        text: "",
        attachments: [
          { ...file, path: "notes.md", source: { type: "artifact", artifactId: "a1" } },
        ],
      }),
    ).toThrow("Artifact attachments must be resolved to a path or base64 before sending");
  });
});
