import { describe, expect, it } from "vitest";
import {
  BotResultChecklistResponse,
  CapabilityId,
  HomeProjectRequest,
  MaterialRef,
  PatchBotResultChecklistItemRequest,
  ProjectMaterialItem,
  ProjectMaterialPreviewResponse,
  ProjectMaterialsListResponse,
  SendMessageRequest,
  StartSessionRequest,
} from "../src";

const SAMPLE_SHA = "a".repeat(64);

const SAMPLE_MATERIAL = {
  materialId: "bWF0ZXJpYWwtMQ",
  projectId: "p-notes",
  relPath: "docs/event-plan.md",
  title: "Event Plan",
  kind: "document" as const,
  sizeBytes: 1024,
  mtime: "2026-12-14T06:00:00Z",
  sha256: SAMPLE_SHA,
  excerpt: "Venue booking checklist and guest schedule.",
  truncated: false,
};

describe("project-materials and bot result checklists wire contracts (§46, §28)", () => {
  it("registers §28 Phase B capability ids", () => {
    expect(CapabilityId.parse("projects.materials")).toBe("projects.materials");
    expect(CapabilityId.parse("sessions.material_ref_guard")).toBe("sessions.material_ref_guard");
    expect(CapabilityId.parse("bots.result_checklists")).toBe("bots.result_checklists");
  });

  it("parses B1 list and preview responses and rejects invalid sha256 or kind", () => {
    const list = ProjectMaterialsListResponse.parse({
      projectId: "p-notes",
      items: [SAMPLE_MATERIAL],
    });
    expect(list.items).toHaveLength(1);
    expect(list.items[0]?.relPath).toBe("docs/event-plan.md");

    const previewText = ProjectMaterialPreviewResponse.parse({
      ...SAMPLE_MATERIAL,
      content: "# Event Plan\nVenue confirmed.",
      previewAvailable: true,
    });
    expect(previewText.previewAvailable).toBe(true);
    expect(previewText.content).toContain("Venue confirmed.");

    const previewBinary = ProjectMaterialPreviewResponse.parse({
      ...SAMPLE_MATERIAL,
      kind: "other",
      content: null,
      previewAvailable: false,
    });
    expect(previewBinary.previewAvailable).toBe(false);
    expect(previewBinary.content).toBeNull();

    expect(() => ProjectMaterialItem.parse({ ...SAMPLE_MATERIAL, sha256: "short" })).toThrow();
    expect(() =>
      ProjectMaterialItem.parse({ ...SAMPLE_MATERIAL, sha256: "A".repeat(64) }),
    ).toThrow();
    expect(() => ProjectMaterialItem.parse({ ...SAMPLE_MATERIAL, kind: "binary" })).toThrow();
  });

  it("accepts optional materialRef on B3 send request schemas", () => {
    const ref = MaterialRef.parse({
      id: SAMPLE_MATERIAL.materialId,
      projectId: SAMPLE_MATERIAL.projectId,
      sha256: SAMPLE_SHA,
      kind: "document",
    });

    const startReq = StartSessionRequest.parse({
      projectId: "p-notes",
      input: { text: "Summarize this plan" },
      materialRef: ref,
    });
    expect(startReq.materialRef?.id).toBe(SAMPLE_MATERIAL.materialId);

    const msgReq = SendMessageRequest.parse({
      input: { text: "Revise section 2" },
      materialRef: ref,
    });
    expect(msgReq.materialRef?.sha256).toBe(SAMPLE_SHA);

    const homeReq = HomeProjectRequest.parse({
      projectId: "p-notes",
      input: { text: "Prepare summary" },
      materialRef: ref,
    });
    expect(homeReq.materialRef?.kind).toBe("document");
  });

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
