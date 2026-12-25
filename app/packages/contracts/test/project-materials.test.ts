import { describe, expect, it } from "vitest";
import { BotResultChecklistResponse, PatchBotResultChecklistItemRequest } from "../src";

describe("project-materials and bot result checklists wire contracts (§46, §28)", () => {
  it("enforces B2 checklist strict patch body and non-approval/non-runDone invariants", () => {
    const checklist = BotResultChecklistResponse.parse({
      botId: "bot-event",
      blockId: "blk-checklist-1",
      conversationId: "conv-1",
      items: [
        {
          itemId: "item-venue",
          checked: true,
          updatedAt: "2026-12-14T06:10:00Z",
        },
      ],
      isRunDoneTruth: false,
      createsApproval: false,
    });
    expect(checklist.isRunDoneTruth).toBe(false);
    expect(checklist.createsApproval).toBe(false);

    expect(() =>
      BotResultChecklistResponse.parse({
        ...checklist,
        isRunDoneTruth: true,
      }),
    ).toThrow();
    expect(() =>
      BotResultChecklistResponse.parse({
        ...checklist,
        createsApproval: true,
      }),
    ).toThrow();

    const validPatch = PatchBotResultChecklistItemRequest.parse({
      checked: true,
      conversationId: "conv-1",
    });
    expect(validPatch.checked).toBe(true);

    expect(() =>
      PatchBotResultChecklistItemRequest.parse({
        checked: true,
        label: "unpersisted label must fail",
      }),
    ).toThrow();
  });
});
