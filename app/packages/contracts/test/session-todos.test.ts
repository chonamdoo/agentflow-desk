import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  ActiveTodoPlan,
  checkWorkItemMutation,
  FallbackTodoToolResponse,
  resolveTodoTrackingMode,
  SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES,
  SESSION_TODO_CONTRACT_VERSION,
  SESSION_TODO_FALLBACK_TOOL_NAME,
  SESSION_TODO_MAX_ENTRIES,
  SESSION_TODO_MAX_ENTRY_ID_CHARS,
  SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN,
  SESSION_TODO_MAX_TEXT_CHARS,
  SESSION_TODO_STALL_REMINDER_MAX_BYTES,
  SESSION_WORK_ITEMS_MAX_ROWS,
  SessionWorkItem,
  TodoTrackingCapability,
  TodoTrackingContext,
  TodoTrackingDecision,
  UNKNOWN_TODO_TRACKING_CAPABILITY,
  validateCompactionSummary,
  validateFallbackTodoToolRequest,
  validateStallReminder,
  validateTodoPlanChangeEnvelope,
  WorkItemActor,
  WorkItemConflictCode,
  WorkItemProtectionPolicy,
} from "../src";

const fixtureDir = resolve(import.meta.dirname, "../../../../design/fixtures/session-todos/v1");

function loadFixture<T>(fileName: string): T {
  return JSON.parse(readFileSync(resolve(fixtureDir, fileName), "utf8")) as T;
}

describe("session-todos v1 fixtures (ADR-0042)", () => {
  it("shares schema version 1 and contains no forbidden internal tier tokens", () => {
    const files = [
      "01-todo-tracking-modes.json",
      "02-plan-change-and-lifecycle.json",
      "03-work-item-protection-conflicts.json",
      "04-fallback-mcp-and-compaction-budget.json",
      "05-access-control-and-completion-boundary.json",
    ];
    const forbiddenSnake = `${"class"}_${"b"}`;
    const forbiddenCompact = `${"class"}${"b"}`;
    for (const file of files) {
      const raw = readFileSync(resolve(fixtureDir, file), "utf8");
      const doc = JSON.parse(raw) as { schema: number };
      expect(doc.schema, file).toBe(SESSION_TODO_CONTRACT_VERSION);
      expect(raw.toLowerCase(), file).not.toContain(forbiddenSnake);
      expect(raw.toLowerCase(), file).not.toContain(forbiddenCompact);
    }
  });

  it("matches all 01-todo-tracking-modes.json cases and fail-closes unknown capabilities", () => {
    const doc = loadFixture<{
      schema: number;
      cases: Array<{
        name: string;
        capability: unknown;
        context: unknown;
        expected: unknown;
      }>;
      missingAndFutureFallback: {
        emptyObject: unknown;
        futureUnknown: unknown;
      };
    }>("01-todo-tracking-modes.json");

    expect(doc.cases.length).toBe(17);
    for (const c of doc.cases) {
      const cap = TodoTrackingCapability.parse(c.capability);
      const ctx = TodoTrackingContext.parse(c.context);
      const expected = TodoTrackingDecision.parse(c.expected);
      const actual = resolveTodoTrackingMode(cap, ctx);
      expect(actual, c.name).toEqual(expected);
      expect(actual.exposeFallbackMcp, c.name).toBe(actual.mode === "fallback_mcp_todo_tool");
      expect(actual.rejectDirectFallbackCall, c.name).toBe(!actual.exposeFallbackMcp);
    }

    const emptyCap = TodoTrackingCapability.parse(doc.missingAndFutureFallback.emptyObject);
    expect(emptyCap).toEqual(UNKNOWN_TODO_TRACKING_CAPABILITY);
    const futureCap = TodoTrackingCapability.parse(doc.missingAndFutureFallback.futureUnknown);
    expect(futureCap.nativeAvailability).toBe("unknown");
    expect(futureCap.captureKind).toBe("none");

    const stdCtx = TodoTrackingContext.parse({
      permissionAllowsMutation: true,
      sessionScope: "standard",
    });
    expect(resolveTodoTrackingMode(emptyCap, stdCtx).mode).toBe("observe_only");
    expect(resolveTodoTrackingMode(emptyCap, stdCtx).reason).toBe("unknown_capability_fail_closed");
    expect(resolveTodoTrackingMode(futureCap, stdCtx).mode).toBe("observe_only");
    expect(resolveTodoTrackingMode(futureCap, stdCtx).reason).toBe(
      "unknown_capability_fail_closed",
    );
  });

  it("matches 02-plan-change-and-lifecycle.json null vs explicit clear and envelope validation", () => {
    const doc = loadFixture<{
      snapshots: {
        neverEmitted: unknown;
        explicitClear: unknown;
        activePlan: unknown;
      };
      validEnvelopes: Array<{ name: string; envelope: unknown }>;
      rejectedEnvelopes: Array<{ name: string; expectedError: string; envelope: unknown }>;
      turnCloseSemantics: {
        outerCardClosesWithoutCompletingInnerSteps: boolean;
        outerCardTerminalStates: string[];
        synthesizesRunDone: boolean;
      };
    }>("02-plan-change-and-lifecycle.json");

    expect(ActiveTodoPlan.parse(doc.snapshots.neverEmitted)).toBeNull();
    const cleared = ActiveTodoPlan.parse(doc.snapshots.explicitClear);
    expect(cleared).not.toBeNull();
    expect(cleared?.active).toBe(false);
    expect(cleared?.entries).toEqual([]);
    const active = ActiveTodoPlan.parse(doc.snapshots.activePlan);
    expect(active?.active).toBe(true);
    expect(active?.entries).toHaveLength(2);

    for (const item of doc.validEnvelopes) {
      const res = validateTodoPlanChangeEnvelope(item.envelope);
      expect(res.ok, item.name).toBe(true);
    }
    for (const item of doc.rejectedEnvelopes) {
      const res = validateTodoPlanChangeEnvelope(item.envelope);
      expect(res.ok, item.name).toBe(false);
      if (!res.ok) {
        expect(res.error, item.name).toBe(item.expectedError);
      }
    }

    expect(doc.turnCloseSemantics.outerCardClosesWithoutCompletingInnerSteps).toBe(true);
    expect(doc.turnCloseSemantics.synthesizesRunDone).toBe(false);
  });

  it("matches 03-work-item-protection-conflicts.json policies and optional SessionWorkItem fields", () => {
    const doc = loadFixture<{
      maxRows: number;
      autoCopyAiPlanToWorkItems: boolean;
      conflictCodes: string[];
      mutationCases: Array<{
        name: string;
        policy: unknown;
        actor: unknown;
        expectedRevision: number | null;
        isCallerChosenCreate: boolean;
        targetStatus: string | null;
        forgeUserConfirmed: boolean;
        expectedError: string | null;
      }>;
    }>("03-work-item-protection-conflicts.json");

    expect(doc.maxRows).toBe(SESSION_WORK_ITEMS_MAX_ROWS);
    expect(doc.autoCopyAiPlanToWorkItems).toBe(false);
    expect(doc.conflictCodes).toEqual([...WorkItemConflictCode.options]);

    for (const item of doc.mutationCases) {
      const policy = WorkItemProtectionPolicy.parse(item.policy);
      const actor = WorkItemActor.parse(item.actor);
      const actual = checkWorkItemMutation(policy, {
        actor,
        expectedRevision: item.expectedRevision,
        isCallerChosenCreate: item.isCallerChosenCreate,
        targetStatus: item.targetStatus,
        forgeUserConfirmed: item.forgeUserConfirmed,
      });
      expect(actual, item.name).toBe(item.expectedError);
    }

    const parsedItem = SessionWorkItem.parse({
      id: "wi-1",
      sessionId: "sess-1",
      projectId: "proj-1",
      originTurnSeq: 1,
      title: "Protected row",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "open",
      evidenceRef: null,
      revision: 3,
      pinned: true,
      humanProtected: true,
      lastEditor: "human",
      terminalLocked: false,
      createdAt: "2026-12-26T00:00:00Z",
      updatedAt: "2026-12-26T00:00:00Z",
    });
    expect(parsedItem.pinned).toBe(true);
    expect(parsedItem.humanProtected).toBe(true);
    expect(parsedItem.lastEditor).toBe("human");
    expect(parsedItem.terminalLocked).toBe(false);
  });

  it("matches 04-fallback-mcp-and-compaction-budget.json requests and byte budgets", () => {
    const doc = loadFixture<{
      toolName: string;
      budgets: {
        maxEntries: number;
        maxTextChars: number;
        maxEntryIdChars: number;
        compactionSummaryMaxBytes: number;
        stallReminderMaxBytes: number;
        maxStallRemindersPerTurn: number;
      };
      validRequests: Array<{ name: string; request: unknown; response: unknown }>;
      rejectedRequests: Array<{ name: string; expectedError: string; request: unknown }>;
    }>("04-fallback-mcp-and-compaction-budget.json");

    expect(doc.toolName).toBe(SESSION_TODO_FALLBACK_TOOL_NAME);
    expect(doc.budgets).toEqual({
      maxEntries: SESSION_TODO_MAX_ENTRIES,
      maxTextChars: SESSION_TODO_MAX_TEXT_CHARS,
      maxEntryIdChars: SESSION_TODO_MAX_ENTRY_ID_CHARS,
      compactionSummaryMaxBytes: SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES,
      stallReminderMaxBytes: SESSION_TODO_STALL_REMINDER_MAX_BYTES,
      maxStallRemindersPerTurn: SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN,
    });

    for (const item of doc.validRequests) {
      expect(validateFallbackTodoToolRequest(item.request).ok, item.name).toBe(true);
      expect(FallbackTodoToolResponse.safeParse(item.response).success, item.name).toBe(true);
    }
    for (const item of doc.rejectedRequests) {
      const res = validateFallbackTodoToolRequest(item.request);
      expect(res.ok, item.name).toBe(false);
      if (!res.ok) {
        expect(res.error, item.name).toBe(item.expectedError);
      }
    }

    expect(
      validateCompactionSummary("a".repeat(SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES)),
    ).toBeNull();
    expect(
      validateCompactionSummary("a".repeat(SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES + 1)),
    ).toBe("compaction_summary_too_large");
    expect(validateCompactionSummary("ok\0bad")).toBe("compaction_summary_contains_nul");
    expect(validateStallReminder("r".repeat(SESSION_TODO_STALL_REMINDER_MAX_BYTES), 0)).toBeNull();
    expect(validateStallReminder("r".repeat(SESSION_TODO_STALL_REMINDER_MAX_BYTES + 1), 0)).toBe(
      "stall_reminder_too_large",
    );
    expect(validateStallReminder("again", 1)).toBe("stall_reminder_limit_exceeded");
  });

  it("matches 05-access-control-and-completion-boundary.json invariants", () => {
    const doc = loadFixture<{
      callerMatrix: Array<{
        caller: string;
        canMutateTodo: boolean;
        canReceiveReadUpdates: boolean;
      }>;
      hostHarnessIsolation: {
        envFlag: string;
        wireReasonWhenDisabled: string;
        fallbackToolExposed: boolean;
        nativeModeUnaffected: boolean;
      };
      completionBoundary: {
        aiPlanCompletedSynthesizesRunDone: boolean;
        turnEndAutoCompletesSteps: boolean;
        autoCopyToWorkItems: boolean;
        liveTodoStreamWhenOnlyFallbackMcpAvailable: boolean;
        capabilityIdRegisteredInS0: boolean;
      };
    }>("05-access-control-and-completion-boundary.json");

    expect(doc.callerMatrix).toHaveLength(9);
    const mobileReadonly = doc.callerMatrix.find((row) => row.caller === "mobile_readonly");
    expect(mobileReadonly?.canMutateTodo).toBe(false);
    expect(mobileReadonly?.canReceiveReadUpdates).toBe(true);
    expect(doc.hostHarnessIsolation.wireReasonWhenDisabled).toBe("host_harness_disabled");
    expect(doc.hostHarnessIsolation.fallbackToolExposed).toBe(false);
    expect(doc.hostHarnessIsolation.nativeModeUnaffected).toBe(true);
    expect(doc.completionBoundary.aiPlanCompletedSynthesizesRunDone).toBe(false);
    expect(doc.completionBoundary.turnEndAutoCompletesSteps).toBe(false);
    expect(doc.completionBoundary.autoCopyToWorkItems).toBe(false);
    expect(doc.completionBoundary.liveTodoStreamWhenOnlyFallbackMcpAvailable).toBe(false);
    expect(doc.completionBoundary.capabilityIdRegisteredInS0).toBe(false);
  });
});
