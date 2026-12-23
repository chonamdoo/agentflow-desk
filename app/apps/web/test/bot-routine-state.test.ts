import { describe, expect, it } from "vitest";
import {
  type BotApiSummaryRow,
  type BotDetailPayload,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
} from "@/components/bots/bots-api";

const bot: BotApiSummaryRow = {
  botId: "bot-1",
  slug: "bot-1",
  displayName: "점검 봇",
  kind: "primary",
  role: "assistant",
  soulSha256: "a".repeat(64),
  autonomyLevel: 1,
  execTier: 1,
  policyEpoch: 1,
  state: "active",
};

function read(state: string, watchDisabled: boolean) {
  const detail: BotDetailPayload = {
    bot,
    routines: [{ routineId: "bot-1:daily", triggerKind: "cron", state, watchDisabled }],
  };
  return mergeBotDetailIntoRosterItem(mapApiBotToRosterItem(bot), detail).routines[0];
}

describe("a routine's state from the server", () => {
  it.each([
    ["enabled", false, false],
    ["paused", false, true],
    ["enabled", true, true],
  ])("reads %s with watchDisabled %s as paused %s", (state, watchDisabled, paused) => {
    expect(read(state, watchDisabled)).toMatchObject({ routineId: "bot-1:daily", paused });
  });

  it("carries no precheck or last tick value", () => {
    expect(Object.keys(read("enabled", false) ?? {})).toEqual(
      expect.not.arrayContaining(["precheckStatus", "lastTickResult"]),
    );
  });
});
