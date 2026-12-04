import { RoomActionKindSchema, RoomReplyTargetSchema } from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";

describe("RoomReplyTargetSchema and RoomActionKindSchema", () => {
  it("accepts bot and all reply targets and rejects malformed payloads", () => {
    expect(RoomReplyTargetSchema.parse({ mode: "bot", botId: "bot-design" })).toEqual({
      mode: "bot",
      botId: "bot-design",
    });
    expect(RoomReplyTargetSchema.parse({ mode: "all" })).toEqual({ mode: "all" });

    expect(RoomReplyTargetSchema.safeParse({ mode: "bot", botId: "   " }).success).toBe(false);
    expect(RoomReplyTargetSchema.safeParse({ mode: "bot" }).success).toBe(false);
    expect(RoomReplyTargetSchema.safeParse({ mode: "all", botId: "extra" }).success).toBe(false);
    expect(RoomReplyTargetSchema.safeParse({ mode: "auto" }).success).toBe(false);
  });

  it("accepts all supported room card action kinds and rejects unknown kinds", () => {
    const allowed = [
      "save_research_artifact",
      "generate_wireframe_preview",
      "start_coding_new_branch",
      "create_new_project",
      "continue_with_bot",
      "dismiss",
    ] as const;
    for (const kind of allowed) {
      expect(RoomActionKindSchema.parse(kind)).toBe(kind);
    }
    expect(RoomActionKindSchema.safeParse("delete_repo").success).toBe(false);
  });
});
