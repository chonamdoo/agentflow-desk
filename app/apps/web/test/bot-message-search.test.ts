import { describe, expect, it } from "vitest";
import { matchingMessages } from "@/components/bots/bot-message-search";
import type { BotChatMessageRow } from "@/components/bots/bots-api";

const first: BotChatMessageRow = {
  messageId: "first",
  botId: "selected",
  conversationId: "current",
  seq: 1,
  role: "user",
  content: "점검 항목 [Alpha]",
  createdAt: 1,
};
const rows = [
  first,
  { ...first, conversationId: "old" },
  { ...first, botId: "hidden" },
  { ...first, messageId: "second", content: "확인" },
];
describe("loaded bot message search", () => {
  it("matches the active bot and conversation only", () => {
    expect(matchingMessages(rows, "selected", "current", "점검")).toEqual([first]);
    expect(matchingMessages(rows, "selected", null, "점검")).toEqual([]);
  });
  it("matches Korean input and case-insensitive literal text", () => {
    for (const term of ["점검".normalize("NFD"), " [aLPHA] "])
      expect(matchingMessages(rows, "selected", "current", term)).toEqual([first]);
    for (const term of ["  ", ".*", "[alpha]$"])
      expect(matchingMessages(rows, "selected", "current", term)).toEqual([]);
  });
});
