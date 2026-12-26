import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  ActiveTodoPlan,
  SESSION_TODO_MAX_ENTRIES,
  SESSION_TODO_MAX_TEXT_CHARS,
  SessionWorkItem,
  SessionWorkItemDoneReport,
  SessionWorkItemMutationResponse,
  SessionWorkItemsListResponse,
  SessionWorkItemsUpdatedPayload,
  WorkItemConflictCode,
} from "../src";

const fixtureDir = resolve(import.meta.dirname, "../../../../design/fixtures/session-todos/v1");

function loadFixture<T>(fileName: string): T {
  return JSON.parse(readFileSync(resolve(fixtureDir, fileName), "utf8")) as T;
}

function makeEntry(overrides: Record<string, unknown> = {}) {
  return {
    entryId: "e1",
    position: 0,
    entryRevision: 1,
    text: "Valid step",
    status: "pending",
    source: "native_tool",
    ...overrides,
  };
}

function makeSnapshot(overrides: Record<string, unknown> = {}) {
  return {
    planId: "plan-1",
    rootThreadId: "thr-1",
    generation: 1,
    planRevision: 1,
    active: true,
    source: "native_tool",
    turnId: "turn-1",
    lastSeq: 1,
    entries: [makeEntry()],
    ...overrides,
  };
}

describe("session-todos wire schemas", () => {
  it("parses null, explicit clear, and active snapshots from fixture 02", () => {
    const doc = loadFixture<{
      snapshots: {
        neverEmitted: unknown;
        explicitClear: unknown;
        activePlan: unknown;
      };
    }>("02-plan-change-and-lifecycle.json");

    expect(ActiveTodoPlan.parse(doc.snapshots.neverEmitted)).toBeNull();
    const cleared = ActiveTodoPlan.parse(doc.snapshots.explicitClear);
    expect(cleared?.active).toBe(false);
    expect(cleared?.entries).toEqual([]);
    const active = ActiveTodoPlan.parse(doc.snapshots.activePlan);
    expect(active?.active).toBe(true);
    expect(active?.entries).toHaveLength(2);
  });

  it("allows nullable nativeId/supersedesId, rejects sourceCursor string or null, and maps done or unknown status", () => {
    const parsed = ActiveTodoPlan.safeParse(
      makeSnapshot({
        entries: [
          makeEntry({ entryId: "e1", nativeId: null, supersedesId: null, status: "done" }),
          makeEntry({ entryId: "e2", position: 1, status: "future_status" }),
        ],
      }),
    );
    expect(parsed.success).toBe(true);
    if (!parsed.success) return;
    expect(parsed.data?.entries[0]?.nativeId).toBeNull();
    expect(parsed.data?.entries[0]?.status).toBe("completed");
    expect(parsed.data?.entries[1]?.status).toBe("pending");

    expect(ActiveTodoPlan.safeParse(makeSnapshot({ sourceCursor: "seq-10" })).success).toBe(false);
    expect(ActiveTodoPlan.safeParse(makeSnapshot({ sourceCursor: null })).success).toBe(false);
  });

  it("maps unknown string status inside fixture 02 activePlan to pending and rejects sourceCursor", () => {
    const doc = loadFixture<{
      snapshots: {
        activePlan: {
          entries: Array<Record<string, unknown>>;
        } & Record<string, unknown>;
      };
    }>("02-plan-change-and-lifecycle.json");
    const mutated = {
      ...doc.snapshots.activePlan,
      entries: doc.snapshots.activePlan.entries.map((entry, idx) =>
        idx === 0 ? { ...entry, status: "future_status" } : entry,
      ),
    };
    const parsed = ActiveTodoPlan.parse(mutated);
    expect(parsed?.entries[0]?.status).toBe("pending");
    expect(parsed?.entries[1]?.status).toBe("in_progress");
    expect(
      ActiveTodoPlan.safeParse({ ...doc.snapshots.activePlan, sourceCursor: "seq-10" }).success,
    ).toBe(false);
    expect(
      ActiveTodoPlan.safeParse({ ...doc.snapshots.activePlan, sourceCursor: null }).success,
    ).toBe(false);
  });

  it("rejects duplicate entryId, NUL, bidi controls, overlong text, and >256 entries", () => {
    expect(
      ActiveTodoPlan.safeParse(
        makeSnapshot({
          entries: [makeEntry({ entryId: "dup" }), makeEntry({ entryId: "dup", position: 1 })],
        }),
      ).success,
    ).toBe(false);
    expect(
      ActiveTodoPlan.safeParse(makeSnapshot({ entries: [makeEntry({ text: "bad\0text" })] }))
        .success,
    ).toBe(false);
    expect(
      ActiveTodoPlan.safeParse(makeSnapshot({ entries: [makeEntry({ text: "bad\u202etext" })] }))
        .success,
    ).toBe(false);
    expect(
      ActiveTodoPlan.safeParse(
        makeSnapshot({
          entries: [makeEntry({ text: "a".repeat(SESSION_TODO_MAX_TEXT_CHARS + 1) })],
        }),
      ).success,
    ).toBe(false);
    expect(
      ActiveTodoPlan.safeParse(
        makeSnapshot({
          entries: Array.from({ length: SESSION_TODO_MAX_ENTRIES + 1 }, (_, i) =>
            makeEntry({ entryId: `e-${i}`, position: i }),
          ),
        }),
      ).success,
    ).toBe(false);
    expect(
      ActiveTodoPlan.safeParse(
        makeSnapshot({
          entries: [makeEntry({ entryId: "e1", supersedesId: "e1" })],
        }),
      ).success,
    ).toBe(false);
  });

  it("rejects missing, null, or non-string status", () => {
    const missingStatus = makeEntry();
    delete (missingStatus as { status?: unknown }).status;

    for (const bad of [missingStatus, makeEntry({ status: null }), makeEntry({ status: 42 })]) {
      expect(ActiveTodoPlan.safeParse(makeSnapshot({ entries: [bad] })).success).toBe(false);
    }
  });

  it("drops null or unknown lastEditor on SessionWorkItem and aligns conflict codes with fixture 03", () => {
    const doc = loadFixture<{ conflictCodes: string[] }>("03-work-item-protection-conflicts.json");
    expect(doc.conflictCodes).toEqual([...WorkItemConflictCode.options]);

    const base = {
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
      createdAt: "2026-12-26T00:00:00Z",
      updatedAt: "2026-12-26T00:00:00Z",
    };

    expect(SessionWorkItem.parse({ ...base, lastEditor: "human" }).lastEditor).toBe("human");
    expect(SessionWorkItem.parse({ ...base, lastEditor: null }).lastEditor).toBeUndefined();
    expect(
      SessionWorkItem.parse({ ...base, lastEditor: "future_actor" }).lastEditor,
    ).toBeUndefined();
  });

  it("parses optional nullable doneReport on SessionWorkItem and rejects malformed objects", () => {
    const base = {
      id: "wi-done-1",
      sessionId: "sess-1",
      projectId: "proj-1",
      originTurnSeq: 2,
      title: "Report completion evidence",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "in_progress" as const,
      evidenceRef: null,
      revision: 2,
      createdAt: "2026-12-27T00:00:00Z",
      updatedAt: "2026-12-27T00:00:00Z",
    };

    expect(SessionWorkItem.parse(base).doneReport).toBeUndefined();
    expect(SessionWorkItem.parse({ ...base, doneReport: null }).doneReport).toBeNull();

    const report = SessionWorkItemDoneReport.parse({
      evidence: "cargo test -p af-desk-server passed",
      reportedAt: "2026-12-27T04:40:00Z",
    });
    const withReport = SessionWorkItem.parse({ ...base, doneReport: report });
    expect(withReport.doneReport).toEqual(report);

    expect(
      SessionWorkItemsListResponse.parse({
        sessionId: "sess-1",
        workItems: [withReport],
        completionAuthority: "user_or_verified_evidence_only",
        isRunDoneTruth: false,
      }).workItems[0]?.doneReport,
    ).toEqual(report);

    expect(
      SessionWorkItemMutationResponse.parse({
        sessionId: "sess-1",
        workItem: withReport,
        workItems: [withReport],
        seq: 5,
        deduplicated: false,
        completionAuthority: "user_or_verified_evidence_only",
        isRunDoneTruth: false,
      }).workItem.doneReport,
    ).toEqual(report);

    expect(
      SessionWorkItemsUpdatedPayload.parse({
        sessionId: "sess-1",
        workItem: withReport,
        action: "transitioned",
      }).workItem.doneReport,
    ).toEqual(report);

    expect(
      SessionWorkItem.safeParse({ ...base, doneReport: { evidence: "missing timestamp" } }).success,
    ).toBe(false);
    expect(
      SessionWorkItem.safeParse({ ...base, doneReport: { reportedAt: "2026-12-27T04:40:00Z" } })
        .success,
    ).toBe(false);
    expect(SessionWorkItem.safeParse({ ...base, doneReport: "plain text" }).success).toBe(false);
  });
});
