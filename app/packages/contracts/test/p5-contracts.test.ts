import { describe, expect, it } from "vitest";
import {
  BOT_TEMPLATE_CATEGORIES,
  BotTemplateListingV1Schema,
  CapabilityGateResultSchema,
  ExtensionManifestSchema,
  FromALinkPreviewResultSchema,
  MCP_REQUEST_HEADERS,
  McpTaskRecordSchema,
  McpTaskWire2025Schema,
  McpTaskWire2026Schema,
  RoutineSafeDryRunResultSchema,
  ShimReportOutputSchema,
  SubscriptionStepOutputSchema,
  VerifiedScopeReceiptSchema,
  WorkBoardRowSchema,
  WorkBoardSnapshotSchema,
} from "../src";

const SHA = "a".repeat(64);

describe("Phase-5 shared contracts (Wave 0)", () => {
  it("includes mcp-method and mcp-name in MCP_REQUEST_HEADERS", () => {
    expect(MCP_REQUEST_HEADERS).toContain("mcp-protocol-version");
    expect(MCP_REQUEST_HEADERS).toContain("mcp-session-id");
    expect(MCP_REQUEST_HEADERS).toContain("mcp-method");
    expect(MCP_REQUEST_HEADERS).toContain("mcp-name");
  });

  it("validates template gallery listings, From a link results, and safe routine dry-run", () => {
    expect(BOT_TEMPLATE_CATEGORIES.map((c) => c.id)).toContain("support_triage");
    const listing = BotTemplateListingV1Schema.parse({
      templateId: "pr_review",
      packId: "pr_review",
      packVersion: 1,
      galleryCategory: "coding",
      titleKo: "PR 리뷰",
      summaryKo: "PR 변경점을 점검하고 초안 코멘트를 작성합니다.",
      source: "builtin",
      sampleChatMd: "요약 샘플",
      firstStepsKo: ["대상 저장소를 확인합니다.", "승인 없이 외부에 쓰지 않습니다."],
      bundledSkills: [{ skillId: "pr-review-checklist", nameKo: "PR 리뷰 체크리스트" }],
      defaultTriggers: [{ label: "first_chat", whenKo: "PR 리뷰를 요청받을 때" }],
      integrations: [
        { slot: "github", displayName: "GitHub", requirement: "optional", state: "not_connected" },
      ],
    });
    expect(listing.templateId).toBe("pr_review");

    expect(
      FromALinkPreviewResultSchema.parse({
        ok: false,
        code: "redirect_blocked",
        messageKo: "리다이렉트는 허용되지 않습니다.",
      }).ok,
    ).toBe(false);

    expect(
      RoutineSafeDryRunResultSchema.parse({
        ok: true,
        botId: "bot-1",
        routineId: "rt-1",
        runId: "run-1",
        routineRemainedPaused: true,
        externalWritesAttempted: 0,
        state: "DONE",
        summary: "Dry run summary",
      }).externalWritesAttempted,
    ).toBe(0);
  });

  it("validates Dual MCP wire schemas, task record, extension manifest, shim report, and subscription FSM", () => {
    expect(
      McpTaskWire2025Schema.parse({
        task: { taskId: "t1", status: "working", ttl: 60_000, pollInterval: 1000 },
      }).task.taskId,
    ).toBe("t1");

    expect(
      McpTaskWire2026Schema.parse({
        resultType: "task",
        taskId: "t2",
        status: "working",
        ttlMs: null,
      }).taskId,
    ).toBe("t2");

    expect(
      McpTaskRecordSchema.parse({
        serverId: "srv-1",
        taskId: "t2",
        botId: "bot-1",
        runId: "run-1",
        stepId: "step-1",
        toolName: "analyze",
        routeMode: "native",
        shimId: null,
        protocolVersion: "2026-07-28",
        status: "working",
        statusMessage: null,
        ttlMs: null,
        remotePollIntervalMs: 1000,
        effectivePollIntervalMs: 1000,
        nextPollAt: 1000,
        expiresAt: null,
        inputRequestsJson: null,
        needsYouCardId: null,
        sendIntentId: null,
        sendIntentState: null,
        sendIntentPayloadSha256: null,
        stopRequestedAt: null,
        resultSha256: null,
        resultIsError: false,
        errorJson: null,
        createdAt: 1000,
        updatedAt: 1000,
        terminalAt: null,
      }).serverId,
    ).toBe("srv-1");

    expect(
      ExtensionManifestSchema.parse({
        schema: 1,
        id: "ext-mcp-tasks",
        capability: "io.modelcontextprotocol/tasks",
        entry: "./index.mjs",
        shims: ["mcp_tasks_polyfill"],
        metadata: { opaqueKey: true },
      }).id,
    ).toBe("ext-mcp-tasks");

    expect(
      CapabilityGateResultSchema.parse({
        mode: "unavailable",
        capability: "io.modelcontextprotocol/files",
        code: "capability_unavailable",
      }).mode,
    ).toBe("unavailable");

    expect(
      ShimReportOutputSchema.parse({
        ok: true,
        windowDays: 14,
        candidates: [],
        insufficientExposure: ["mcp_tasks_polyfill"],
        unknownShims: [],
      }).windowDays,
    ).toBe(14);

    expect(
      SubscriptionStepOutputSchema.parse({
        nextState: "closed",
        action: "drop_aborted",
        reason: "aborted",
      }).action,
    ).toBe("drop_aborted");
  });

  it("enforces discriminated truth union on WorkBoardRow without shared done boolean and validates Review Alpha receipt", () => {
    const afRow = WorkBoardRowSchema.parse({
      truth: "af",
      rowId: "af:run-1",
      bucket: "in_progress",
      botId: "bot-1",
      delegationId: "del-1",
      projectId: "proj-1",
      afRunId: "run-1",
      cardKey: "bot:step-1",
      cardState: "WORKING",
      title: "Fix parity",
      unread: false,
      updatedAt: 1000,
    });
    expect(afRow.truth).toBe("af");

    expect(() =>
      WorkBoardRowSchema.parse({
        truth: "bot",
        rowId: "bot:run-2",
        bucket: "closed",
        botId: "bot-1",
        runId: "run-2",
        botRunState: "DONE",
        deliverableSealed: true,
        done: true,
        title: "Daily summary",
        unread: false,
        updatedAt: 2000,
      }),
    ).toThrow();

    const snap = WorkBoardSnapshotSchema.parse({
      kind: "snapshot",
      epoch: 1,
      seq: 0,
      asOf: 2000,
      workingCount: 1,
      needsYouCount: 0,
      bots: [
        {
          botId: "bot-1",
          displayName: "Ops Bot",
          workingCount: 1,
          needsYouCount: 0,
          activeRing: true,
          estopped: false,
        },
      ],
      rows: [afRow],
      nextCursor: null,
    });
    expect(snap.epoch).toBe(1);

    const receipt = VerifiedScopeReceiptSchema.parse({
      verifiedScope: [
        {
          check: "cargo test --workspace",
          gitSha: "162f571a",
          environment: "macOS arm64",
          result: "38/38 passed",
        },
      ],
      unverifiedScope: [
        {
          check: "E4",
          reason: "Not defined in P4-BOT-PLATFORM.md",
        },
      ],
    });
    expect(receipt.verifiedScope).toHaveLength(1);
    expect(SHA).toHaveLength(64);
  });
});
