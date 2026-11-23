import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { promptBlocks } from "../src/acp/items";
import { ClaudeEventMapper } from "../src/claude/mapper";
import {
  isTextAttachment,
  isUtf8File,
  omittedNonUtf8Placeholder,
  validateOrDecodeTextBytes,
} from "../src/util/attachment-encoding";

describe("t3code Phase-1 provider guards (#40310 non-UTF-8 attachments, #40265 Claude late-read steer)", () => {
  const dirs: string[] = [];

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("#40310: detects non-UTF-8 text bytes, decodes UTF-16 BOM to UTF-8, and isolates non-UTF-8 ACP file attachments", () => {
    expect(isTextAttachment("export.csv", "text/csv")).toBe(true);
    expect(isTextAttachment("photo.png", "image/png")).toBe(false);

    const gbkBytes = Buffer.from([0xb0, 0xa1, 0x2c, 0xc4, 0xe3, 0xba, 0xc3, 0x0a]);
    const gbkCheck = validateOrDecodeTextBytes(gbkBytes, "export.csv");
    expect(gbkCheck.ok).toBe(false);
    if (!gbkCheck.ok) {
      expect(gbkCheck.reason).toContain("export.csv");
      expect(gbkCheck.reason).toContain("UTF-8");
    }

    const utf16LeBom = Buffer.concat([
      Buffer.from([0xff, 0xfe]),
      Buffer.from("col1,col2\n", "utf16le"),
    ]);
    const utf16Check = validateOrDecodeTextBytes(utf16LeBom, "report.csv");
    expect(utf16Check.ok).toBe(true);
    if (utf16Check.ok) {
      expect(utf16Check.encoding).toBe("utf-16le");
      expect(utf16Check.bytes.toString("utf8")).toBe("col1,col2\n");
    }

    const dir = mkdtempSync(join(tmpdir(), "providers-c40310-"));
    dirs.push(dir);
    const badCsv = join(dir, "export.csv");
    const badExtless = join(dir, "blob-without-ext");
    const goodTxt = join(dir, "notes.txt");
    writeFileSync(badCsv, gbkBytes);
    writeFileSync(badExtless, gbkBytes);
    writeFileSync(goodTxt, "valid utf-8\n", "utf8");

    expect(isUtf8File(badCsv)).toBe(false);
    expect(isUtf8File(goodTxt)).toBe(true);

    const blocks = promptBlocks(
      {
        text: "Check attached files",
        attachments: [
          { type: "file", path: badCsv, name: "export.csv", mediaType: "text/csv" },
          {
            type: "file",
            path: badExtless,
            name: "export-extless.csv",
            mediaType: "application/octet-stream",
          },
          { type: "file", path: goodTxt, name: "notes.txt", mediaType: "text/plain" },
        ],
      },
      true,
    );
    expect(blocks.some((b) => b.type === "resource_link" && b.name === "export.csv")).toBe(false);
    expect(blocks.some((b) => b.type === "resource_link" && b.name === "export-extless.csv")).toBe(
      false,
    );
    expect(
      blocks.some((b) => b.type === "text" && b.text === omittedNonUtf8Placeholder("export.csv")),
    ).toBe(true);
    expect(
      blocks.some(
        (b) => b.type === "text" && b.text === omittedNonUtf8Placeholder("export-extless.csv"),
      ),
    ).toBe(true);
    expect(blocks.some((b) => b.type === "resource_link" && b.name === "notes.txt")).toBe(true);
  });

  it("#40265: Claude mapper finalizes streamed answer before queued_turn_count late-read steer and back-to-back message_start", () => {
    const events: AgentEvent[] = [];
    let seq = 0;
    const mapper = new ClaudeEventMapper({
      sessionId: "s-late-steer",
      cwd: "/tmp/repo",
      emit: (e) => events.push(e),
      newId: () => `id-${++seq}`,
    });
    mapper.start();
    const turnId = mapper.beginTurn();

    mapper.handle({
      type: "stream_event",
      event: { type: "message_start", message: { id: "msg_1" } },
    });
    mapper.handle({
      type: "stream_event",
      event: { type: "content_block_start", index: 0, content_block: { type: "text" } },
    });
    mapper.handle({
      type: "stream_event",
      event: {
        type: "content_block_delta",
        index: 0,
        delta: { type: "text_delta", text: "Primary long answer before steer" },
      },
    });
    mapper.handle({
      type: "result",
      subtype: "success",
      is_error: false,
      queued_turn_count: 1,
      usage: { input_tokens: 10, output_tokens: 20 },
    });

    const completedBeforeSteer = events.filter(
      (e) =>
        e.type === "item.completed" &&
        e.item.kind === "assistant_message" &&
        e.item.id === "msg_1:0",
    );
    expect(completedBeforeSteer).toHaveLength(1);
    if (completedBeforeSteer[0]?.type === "item.completed") {
      expect(completedBeforeSteer[0].item).toMatchObject({
        id: "msg_1:0",
        kind: "assistant_message",
        status: "completed",
        text: "Primary long answer before steer",
      });
    }
    expect(mapper.turnId).toBe(turnId);

    mapper.handle({
      type: "stream_event",
      event: { type: "message_start", message: { id: "msg_2" } },
    });
    mapper.handle({
      type: "stream_event",
      event: { type: "content_block_start", index: 0, content_block: { type: "text" } },
    });
    mapper.handle({
      type: "stream_event",
      event: {
        type: "content_block_delta",
        index: 0,
        delta: { type: "text_delta", text: "Intermediate answer before message_start" },
      },
    });
    mapper.handle({
      type: "stream_event",
      event: { type: "message_start", message: { id: "msg_3" } },
    });
    mapper.handle({
      type: "stream_event",
      event: { type: "content_block_start", index: 0, content_block: { type: "text" } },
    });
    mapper.handle({
      type: "stream_event",
      event: {
        type: "content_block_delta",
        index: 0,
        delta: { type: "text_delta", text: "Final follow-up answer after steer" },
      },
    });
    mapper.handle({
      type: "result",
      subtype: "success",
      is_error: false,
      usage: { input_tokens: 15, output_tokens: 35 },
    });

    const allCompletedAssistantTexts = events
      .filter((e) => e.type === "item.completed" && e.item.kind === "assistant_message")
      .map((e) =>
        e.type === "item.completed" && e.item.kind === "assistant_message" ? e.item.text : "",
      );
    expect(allCompletedAssistantTexts).toEqual([
      "Primary long answer before steer",
      "Intermediate answer before message_start",
      "Final follow-up answer after steer",
    ]);
    expect(events.some((e) => e.type === "turn.completed")).toBe(true);
  });

  it("#40265: Claude mapper emits zero duplicate assistant items when full assistant precedes queued_turn_count result", () => {
    const events: AgentEvent[] = [];
    let seq = 0;
    const mapper = new ClaudeEventMapper({
      sessionId: "s-late-steer-nodup",
      cwd: "/tmp/repo",
      emit: (e) => events.push(e),
      newId: () => `id-${++seq}`,
    });
    mapper.start();
    mapper.beginTurn();

    mapper.handle({
      type: "stream_event",
      event: { type: "message_start", message: { id: "msg_a" } },
    });
    mapper.handle({
      type: "stream_event",
      event: { type: "content_block_start", index: 0, content_block: { type: "text" } },
    });
    mapper.handle({
      type: "stream_event",
      event: {
        type: "content_block_delta",
        index: 0,
        delta: { type: "text_delta", text: "Answer A" },
      },
    });
    mapper.handle({
      type: "assistant",
      message: { id: "msg_a", content: [{ type: "text", text: "Answer A" }] },
    });
    mapper.handle({
      type: "result",
      subtype: "success",
      is_error: false,
      queued_turn_count: 1,
      usage: { input_tokens: 5, output_tokens: 10 },
    });
    mapper.handle({
      type: "assistant",
      message: { id: "msg_b", content: [{ type: "text", text: "Answer B" }] },
    });
    mapper.handle({
      type: "result",
      subtype: "success",
      is_error: false,
      usage: { input_tokens: 8, output_tokens: 15 },
    });

    const completedTexts = events
      .filter((e) => e.type === "item.completed" && e.item.kind === "assistant_message")
      .map((e) =>
        e.type === "item.completed" && e.item.kind === "assistant_message" ? e.item.text : "",
      );
    expect(completedTexts).toEqual(["Answer A", "Answer B"]);
  });
});
