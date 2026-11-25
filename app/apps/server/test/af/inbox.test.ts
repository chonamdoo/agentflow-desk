import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { InboxItem } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type RunningServer, startServer } from "../../src";
import {
  type AfInboxState,
  computeAfInboxItems,
  createAfInboxState,
  isAfInboxId,
  resetAfInboxState,
} from "../../src/af/inbox";
import {
  type AfBoardAllSnapshot,
  ProjectionDb,
  projectionDbPath,
} from "../../src/af/projection-db";
import { Projector } from "../../src/af/projector";
import { AF_ROUTES } from "../../src/af/routes-table";
import { inboxItems } from "../../src/db/schema";
import { homePaths } from "../../src/paths";
import { inboxRoutes } from "../../src/routes/inbox";

function buildTestSnapshot(overrides?: Partial<AfBoardAllSnapshot>): AfBoardAllSnapshot {
  return {
    schema: "af-board/1",
    projects: [
      {
        id: "proj-1",
        path: "/tmp/repo-1",
        board: {
          schema: "af-board/1",
          runs: [
            {
              run: "run-needs-approval",
              desired: "live",
              intent_pending: false,
              origin: "card:1",
              request_id: "req-1",
              attempt: { task: "t1", n: 1 },
              waiting_on: "human_approval",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "NEEDS_YOU",
              actions: [
                {
                  op: "approve",
                  label: "Approve migration",
                  argv: ["continue", "--run", "run-needs-approval", "--approve", "tok-xyz"],
                },
              ],
            },
            {
              run: "run-needs-decision",
              desired: "live",
              intent_pending: false,
              origin: "card:2",
              request_id: "req-2",
              attempt: { task: "t1", n: 1 },
              waiting_on: "human_decision",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "NEEDS_YOU",
              actions: [
                {
                  op: "decide",
                  decision: "choose_db",
                  question: "Which database should we use?",
                  choices: [
                    { label: "Postgres", argv: ["decision", "answer", "--choice", "postgres"] },
                    { label: "SQLite", argv: ["decision", "answer", "--choice", "sqlite"] },
                  ],
                },
              ],
            },
            {
              run: "run-needs-spec",
              desired: "live",
              intent_pending: false,
              origin: "card:3",
              request_id: "req-3",
              attempt: { task: "t1", n: 1 },
              waiting_on: "spec",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "NEEDS_YOU",
              actions: [
                {
                  op: "spec_approve",
                  label: "Approve specification revision 2",
                  rev: 2,
                  delta: "Added inbox sync requirements",
                  argv: ["spec", "approve", "--worktree", "/tmp/wt-spec", "rev-2"],
                },
              ],
            },
            {
              run: "run-blocked",
              desired: "live",
              intent_pending: false,
              origin: "card:4",
              request_id: "req-4",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: ["worktree"], recovery: ["af reconcile --run run-blocked"] },
              lock: { held: false },
              card_state: "BLOCKED",
            },
            {
              run: "run-ready-merge",
              desired: "done",
              intent_pending: false,
              origin: "card:5",
              request_id: "req-5",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "READY_TO_MERGE",
            },
            {
              run: "run-aborting-short",
              desired: "aborted",
              intent_pending: false,
              origin: "card:6",
              request_id: "req-6",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: ["scope"], recovery: [] },
              lock: { held: false },
              card_state: "ABORTING",
            },
            {
              run: "run-aborting-long-recovery",
              desired: "aborted",
              intent_pending: false,
              origin: "card:7",
              request_id: "req-7",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: {
                pending: ["cgroup"],
                recovery: ["sudo kill -9 1234", "af reconcile --run run-aborting-long-recovery"],
              },
              lock: { held: false },
              card_state: "ABORTING",
            },
            {
              run: "run-aborting-long-empty-recovery",
              desired: "aborted",
              intent_pending: false,
              origin: "card:8",
              request_id: "req-8",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: ["cgroup"], recovery: [] },
              lock: { held: false },
              card_state: "ABORTING",
            },
            {
              run: "run-user-cancelled",
              desired: "aborted",
              intent_pending: false,
              origin: "card:9",
              request_id: "req-9",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "CANCELLED",
            },
            {
              run: "run-user-aborted-blocked",
              desired: "aborted",
              intent_pending: true,
              origin: "card:10",
              request_id: "req-10",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "BLOCKED",
            },
            {
              run: "run-spec-confirm",
              desired: "live",
              intent_pending: false,
              origin: "card:11",
              request_id: "req-11",
              attempt: { task: "t1", n: 1 },
              waiting_on: "spec",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "NEEDS_YOU",
              actions: [
                {
                  op: "spec_confirm",
                  label: "Confirm spec changes",
                  argv: ["spec", "confirm", "--run", "run-spec-confirm"],
                },
              ],
            },
            {
              run: "run-empty-actions-spec",
              desired: "live",
              intent_pending: false,
              origin: "card:12",
              request_id: "req-12",
              attempt: { task: "t1", n: 1 },
              waiting_on: "spec",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "NEEDS_YOU",
              actions: [],
            },
            {
              run: "run-multi-actions",
              desired: "live",
              intent_pending: false,
              origin: "card:13",
              request_id: "req-13",
              attempt: { task: "t1", n: 1 },
              waiting_on: "human_approval",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "NEEDS_YOU",
              actions: [
                {
                  op: "approve",
                  label: "Approve stage 1",
                  argv: ["continue", "--run", "run-multi-actions", "--approve", "tok-1"],
                },
                {
                  op: "decide",
                  decision: "choose_mode",
                  question: "Choose execution mode",
                  choices: [
                    { label: "Fast", argv: ["decision", "answer", "--choice", "fast"] },
                    { label: "Safe", argv: ["decision", "answer", "--choice", "safe"] },
                  ],
                },
              ],
            },
            {
              run: "run-originless-blocked",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: "req-14",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "BLOCKED",
            },
          ],
          cards: [
            {
              key: "card:1",
              origin: "card:1",
              title: "Approval Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-1",
              run: "run-needs-approval",
              card_state: "NEEDS_YOU",
            },
            {
              key: "card:2",
              origin: "card:2",
              title: "Decision Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-2",
              run: "run-needs-decision",
              card_state: "NEEDS_YOU",
            },
            {
              key: "card:3",
              origin: "card:3",
              title: "Spec Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-3",
              run: "run-needs-spec",
              card_state: "NEEDS_YOU",
            },
            {
              key: "card:4",
              origin: "card:4",
              title: "Blocked Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-4",
              run: "run-blocked",
              card_state: "BLOCKED",
            },
            {
              key: "card:5",
              origin: "card:5",
              title: "Ready Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-5",
              run: "run-ready-merge",
              card_state: "READY_TO_MERGE",
            },
            {
              key: "card:6",
              origin: "card:6",
              title: "Short Aborting Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-6",
              run: "run-aborting-short",
              card_state: "ABORTING",
            },
            {
              key: "card:7",
              origin: "card:7",
              title: "Long Aborting Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-7",
              run: "run-aborting-long-recovery",
              card_state: "ABORTING",
            },
            {
              key: "card:8",
              origin: "card:8",
              title: "Long Aborting Empty Recovery Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-8",
              run: "run-aborting-long-empty-recovery",
              card_state: "ABORTING",
            },
            {
              key: "card:9",
              origin: "card:9",
              title: "Cancelled Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-9",
              run: "run-user-cancelled",
              card_state: "CANCELLED",
            },
            {
              key: "card:10",
              origin: "card:10",
              title: "User Aborted Blocked Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-10",
              run: "run-user-aborted-blocked",
              card_state: "BLOCKED",
            },
            {
              key: "card:11",
              origin: "card:11",
              title: "Spec Confirm Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-11",
              run: "run-spec-confirm",
              card_state: "NEEDS_YOU",
            },
            {
              key: "card:12",
              origin: "card:12",
              title: "Empty Actions Spec Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-12",
              run: "run-empty-actions-spec",
              card_state: "NEEDS_YOU",
            },
            {
              key: "card:13",
              origin: "card:13",
              title: "Multi Action Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-13",
              run: "run-multi-actions",
              card_state: "NEEDS_YOU",
            },
            {
              key: "run:run-originless-blocked",
              origin: null,
              title: "Originless Blocked Task",
              provider: "claude",
              host: "host-1",
              request_id: "req-14",
              run: "run-originless-blocked",
              card_state: "BLOCKED",
            },
          ],
        },
      },
    ],
    ...overrides,
  };
}

describe("C12 computed af INBOX module", () => {
  let tmpHome: string;
  let projDb: ProjectionDb;
  let testState: AfInboxState;

  beforeEach(() => {
    resetAfInboxState();
    tmpHome = mkdtempSync(join(tmpdir(), "af-inbox-test-"));
    projDb = new ProjectionDb(projectionDbPath(tmpHome));
    projDb.applySnapshot(buildTestSnapshot());
    testState = createAfInboxState();
  });

  afterEach(() => {
    projDb.close();
    rmSync(tmpHome, { recursive: true, force: true });
  });

  it("identifies af inbox IDs correctly", () => {
    expect(isAfInboxId("af:proj-1:card:1:approval:0")).toBe(true);
    expect(isAfInboxId("af:proj-1:card:1:approval")).toBe(true);
    expect(isAfInboxId("inbox-session-123")).toBe(false);
    expect(isAfInboxId("")).toBe(false);
  });

  it("computes af items with stable identities and valid schemas across all categories", () => {
    computeAfInboxItems(projDb, undefined, { state: testState, now: 0 });
    const items = computeAfInboxItems(projDb, undefined, { state: testState, now: 35_000 });

    expect(items.length).toBe(13);

    for (const item of items) {
      InboxItem.parse(item);
      expect(item.id.startsWith("af:")).toBe(true);
      expect(item.status).toBe("open");

      if (item.resolution && typeof item.resolution === "object" && "af" in item.resolution) {
        const af = (item.resolution as { af: { op: string; body: unknown } }).af;
        if (af.body !== null) {
          const op = af.op as keyof typeof AF_ROUTES;
          const route = AF_ROUTES[op];
          expect(route).toBeDefined();
          const testBody =
            af.op === "act" && (af.body as { op?: string }).op === "decide"
              ? { ...(af.body as Record<string, unknown>), choice: 0 }
              : af.body;
          const parsed = route.schema.safeParse(testBody);
          expect(parsed.success).toBe(true);
        }
      }
    }

    const approval = items.find((i) => i.id === "af:proj-1:card:1:approval:0");
    expect(approval).toBeDefined();
    expect(approval?.kind).toBe("approval");
    expect(approval?.notify).toBe("needs_you");
    expect(approval?.priority).toBe("high");
    expect(approval?.resolution).toMatchObject({
      af: {
        op: "act",
        endpoint: "/api/af/act",
        body: {
          project: "proj-1",
          run: "run-needs-approval",
          op: "approve",
          index: 0,
          action_key: expect.stringContaining("tok-xyz"),
        },
        project: "proj-1",
        run: "run-needs-approval",
        argv: ["continue", "--run", "run-needs-approval", "--approve", "tok-xyz"],
      },
    });

    const decision = items.find((i) => i.id === "af:proj-1:card:2:question:0");
    expect(decision).toBeDefined();
    expect(decision?.kind).toBe("question");
    expect(decision?.notify).toBe("needs_you");
    expect(decision?.resolution).toMatchObject({
      af: {
        op: "act",
        endpoint: "/api/af/act",
        body: {
          project: "proj-1",
          run: "run-needs-decision",
          op: "decide",
          index: 0,
          action_key: expect.stringContaining("choose_db"),
        },
        project: "proj-1",
        run: "run-needs-decision",
      },
    });

    const spec = items.find((i) => i.id === "af:proj-1:card:3:spec_approval:0");
    expect(spec).toBeDefined();
    expect(spec?.kind).toBe("spec_approval");
    expect(spec?.notify).toBe("needs_you");
    expect(spec?.resolution).toMatchObject({
      af: {
        op: "act",
        endpoint: "/api/af/act",
        body: { project: "proj-1", run: "run-needs-spec", op: "spec_approve", index: 0 },
        project: "proj-1",
        run: "run-needs-spec",
        argv: ["spec", "approve", "--worktree", "/tmp/wt-spec", "rev-2"],
      },
    });

    const specConfirm = items.find((i) => i.id === "af:proj-1:card:11:spec_approval:0");
    expect(specConfirm).toBeDefined();
    expect(specConfirm?.kind).toBe("spec_approval");
    expect(specConfirm?.resolution).toMatchObject({
      af: {
        op: "act",
        endpoint: "/api/af/act",
        body: { project: "proj-1", run: "run-spec-confirm", op: "spec_confirm", index: 0 },
      },
    });

    const emptyActionsSpec = items.find((i) => i.id === "af:proj-1:card:12:spec_approval");
    expect(emptyActionsSpec).toBeDefined();
    expect(emptyActionsSpec?.kind).toBe("spec_approval");
    expect(emptyActionsSpec?.resolution).toMatchObject({
      af: {
        op: "act",
        endpoint: "/api/af/act",
        body: null,
        project: "proj-1",
        waitingOn: "spec",
      },
    });

    const multiAction0 = items.find((i) => i.id === "af:proj-1:card:13:approval:0");
    const multiAction1 = items.find((i) => i.id === "af:proj-1:card:13:question:1");
    expect(multiAction0).toBeDefined();
    expect(multiAction1).toBeDefined();

    const blocked = items.find((i) => i.id === "af:proj-1:card:4:run_failed");
    expect(blocked).toBeDefined();
    expect(blocked?.kind).toBe("run_failed");
    expect(blocked?.notify).toBe("failure");
    expect(blocked?.resolution).toMatchObject({
      af: {
        op: "abort",
        endpoint: "/api/af/abort",
        body: { project: "proj-1", card: "4" },
        project: "proj-1",
      },
    });

    const originlessBlocked = items.find(
      (i) => i.id === "af:proj-1:run:run-originless-blocked:run_failed",
    );
    expect(originlessBlocked).toBeDefined();
    expect(originlessBlocked?.body).not.toBe("none");
    expect(originlessBlocked?.body).toBe("Originless Blocked Task");
    expect(originlessBlocked?.resolution).toMatchObject({
      af: {
        op: "abort-run",
        endpoint: "/api/af/abort-run",
        body: { project: "proj-1", run: "run-originless-blocked" },
        project: "proj-1",
      },
    });

    const prReview = items.find((i) => i.id === "af:proj-1:card:5:pr_review");
    expect(prReview).toBeDefined();
    expect(prReview?.kind).toBe("pr_review");
    expect(prReview?.notify).toBe("needs_you");
    expect(prReview?.resolution).toMatchObject({
      af: {
        op: "publish",
        endpoint: "/api/af/publish",
        body: { project: "proj-1", run: "run-ready-merge" },
        project: "proj-1",
      },
    });

    const stuckRecovery = items.find((i) => i.id === "af:proj-1:card:7:cleanup_failed");
    expect(stuckRecovery).toBeDefined();
    expect(stuckRecovery?.kind).toBe("cleanup_failed");
    expect(stuckRecovery?.notify).toBe("failure");
    expect(stuckRecovery?.body).toContain("sudo kill -9 1234");
    expect(stuckRecovery?.resolution).toMatchObject({
      af: {
        op: "reconcile",
        endpoint: "/api/af/reconcile",
        body: { project: "proj-1", run: "run-aborting-long-recovery" },
        project: "proj-1",
      },
    });

    const stuckEmptyRecovery = items.find((i) => i.id === "af:proj-1:card:8:cleanup_failed");
    expect(stuckEmptyRecovery).toBeDefined();
    expect(stuckEmptyRecovery?.kind).toBe("cleanup_failed");
    expect(stuckEmptyRecovery?.notify).toBe("failure");
    expect(stuckEmptyRecovery?.body).toBe("다음 조작이 정리한다");
    expect(stuckEmptyRecovery?.resolution).toMatchObject({
      af: {
        op: "reconcile",
        endpoint: "/api/af/reconcile",
        body: { project: "proj-1", run: "run-aborting-long-empty-recovery" },
      },
    });
  });

  it("user stop makes no run_failed and short abort makes no cleanup_failed", () => {
    computeAfInboxItems(projDb, undefined, { state: testState, now: 0 });
    const items = computeAfInboxItems(projDb, undefined, { state: testState, now: 10_000 });

    const cancelledItem = items.find((i) => i.id.includes("card:9"));
    expect(cancelledItem).toBeUndefined();

    const shortAbortItem = items.find((i) => i.id.includes("card:6"));
    expect(shortAbortItem).toBeUndefined();

    const userAbortedBlocked = items.find((i) => i.id.includes("card:10"));
    expect(userAbortedBlocked).toBeUndefined();

    const runFailedItems = items.filter((i) => i.kind === "run_failed");
    expect(runFailedItems.length).toBe(2);
    expect(runFailedItems.map((i) => i.id).sort()).toEqual([
      "af:proj-1:card:4:run_failed",
      "af:proj-1:run:run-originless-blocked:run_failed",
    ]);
  });

  it("cleanup_failed timing tracks in-memory aborting duration and shows recovery or fallback", () => {
    const at0 = computeAfInboxItems(projDb, undefined, { state: testState, now: 0 });
    expect(at0.filter((i) => i.kind === "cleanup_failed").length).toBe(0);

    const at30 = computeAfInboxItems(projDb, undefined, { state: testState, now: 30_000 });
    expect(at30.filter((i) => i.kind === "cleanup_failed").length).toBe(0);

    const at31 = computeAfInboxItems(projDb, undefined, { state: testState, now: 31_000 });
    const failedItems = at31.filter((i) => i.kind === "cleanup_failed");
    expect(failedItems.length).toBe(3);

    const withRecovery = failedItems.find((i) => i.id.includes("card:7"));
    expect(withRecovery).toBeDefined();
    expect(withRecovery?.body).toBe(
      "sudo kill -9 1234\naf reconcile --run run-aborting-long-recovery",
    );

    const emptyRecovery = failedItems.find((i) => i.id.includes("card:8"));
    expect(emptyRecovery).toBeDefined();
    expect(emptyRecovery?.body).toBe("다음 조작이 정리한다");
  });

  it("filters computed af inbox items by projectId and status", () => {
    computeAfInboxItems(projDb, undefined, { state: testState, now: 0 });
    const all = computeAfInboxItems(projDb, undefined, { state: testState, now: 35_000 });
    expect(all.length).toBe(13);

    const proj1 = computeAfInboxItems(
      projDb,
      { projectId: "proj-1" },
      { state: testState, now: 35_000 },
    );
    expect(proj1.length).toBe(13);

    const projOther = computeAfInboxItems(
      projDb,
      { projectId: "proj-other" },
      { state: testState, now: 35_000 },
    );
    expect(projOther.length).toBe(0);

    const openOnly = computeAfInboxItems(
      projDb,
      { status: "open" },
      { state: testState, now: 35_000 },
    );
    expect(openOnly.length).toBe(13);

    const resolvedOnly = computeAfInboxItems(
      projDb,
      { status: "resolved" },
      { state: testState, now: 35_000 },
    );
    expect(resolvedOnly.length).toBe(0);

    const dismissedOnly = computeAfInboxItems(
      projDb,
      { status: "dismissed" },
      { state: testState, now: 35_000 },
    );
    expect(dismissedOnly.length).toBe(0);

    const bySession = computeAfInboxItems(
      projDb,
      { sessionId: "session-1" },
      { state: testState, now: 35_000 },
    );
    expect(bySession.length).toBe(0);
  });

  it("maintains stable createdAt across multiple polls", () => {
    computeAfInboxItems(projDb, undefined, { state: testState, now: 1_000 });
    const firstPoll = computeAfInboxItems(projDb, undefined, { state: testState, now: 2_000 });
    const secondPoll = computeAfInboxItems(projDb, undefined, { state: testState, now: 50_000 });

    const approval1 = firstPoll.find((i) => i.id === "af:proj-1:card:1:approval:0");
    const approval2 = secondPoll.find((i) => i.id === "af:proj-1:card:1:approval:0");

    expect(approval1?.createdAt).toBe(approval2?.createdAt);
    expect(approval1?.updatedAt).toBe(approval2?.updatedAt);
  });

  it("disable proof: user stop guard prevents run_failed on user cancelled cards", () => {
    const defaultItems = computeAfInboxItems(projDb, undefined, { state: testState, now: 0 });
    expect(defaultItems.some((i) => i.id.includes("card:10"))).toBe(false);

    const rawCards = projDb.getCards();
    const mutatedCards = rawCards.map((c) =>
      c.key === "card:10" ? { ...c, card_state: "BLOCKED" } : c,
    );
    const mockDb = {
      canReadProjectSnapshot: (project: string) => projDb.canReadProjectSnapshot(project),
      hasAuthoritativeProject: (project: string) => projDb.hasAuthoritativeProject(project),
      getCards: () => mutatedCards,
      getRun: (p: string, r: string) => {
        const actual = projDb.getRun(p, r);
        if (r === "run-user-aborted-blocked" && actual) {
          return {
            ...actual,
            row: {
              ...actual.row,
              desired: "live",
              intent_pending: false,
            },
          };
        }
        return actual;
      },
    } as unknown as ProjectionDb;

    const disabledGuardItems = computeAfInboxItems(mockDb, undefined, {
      state: createAfInboxState(),
      now: 0,
    });
    expect(disabledGuardItems.some((i) => i.id.includes("card:10"))).toBe(true);
  });
});

describe("C12 integration with server DB & GET /api/inbox", () => {
  const TOKEN = "a".repeat(64);
  let serverHome: string;
  let server: RunningServer;
  let projDb: ProjectionDb;
  let testSnapshot: AfBoardAllSnapshot;

  async function startInboxServer(): Promise<RunningServer> {
    const running = await startServer({
      port: 0,
      dataDir: serverHome,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      hostId: "test-host",
      afInvoker: {
        af: async (call) => {
          if (call.argv.includes("--watch")) return new Promise(() => {});
          if (call.argv[0] === "host" && call.argv[1] === "id") {
            return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
          }
          if (call.argv[0] === "doctor") {
            return { code: 0, stdout: '{"doctor":{"scope":{}}}', stderr: "", timedOut: false };
          }
          if (!call.argv.includes("--board")) return new Promise(() => {});
          return { code: 0, stdout: JSON.stringify(testSnapshot), stderr: "", timedOut: false };
        },
        resolveStateRoot: async () => testSnapshot.state_root ?? join(serverHome, "af-state"),
      },
    });
    await vi.waitFor(() => expect(running.getProjectionSnapshot?.()?.projects).toBeDefined());
    return running;
  }

  beforeEach(async () => {
    resetAfInboxState();
    serverHome = mkdtempSync(join(tmpdir(), "af-inbox-server-"));
    projDb = new ProjectionDb(projectionDbPath(serverHome));
    testSnapshot = buildTestSnapshot();
    projDb.applySnapshot(testSnapshot);

    server = await startInboxServer();
  });

  afterEach(async () => {
    await server.close();
    projDb.close();
    rmSync(serverHome, { recursive: true, force: true });
  });

  const apiGet = async (path: string) => {
    const res = await fetch(`${server.url}/api${path}`, {
      method: "GET",
      headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
    });
    return { status: res.status, json: (await res.json()) as unknown };
  };

  it("HTTP integration: /api/inbox routes without explicit state map track PATH_INBOX_STATES across requests", async () => {
    let mockTimeMs = Date.now();
    const testApp = new Hono().route(
      "/api/inbox",
      inboxRoutes(server.services, {
        computeOptions: {
          now: () => mockTimeMs,
        },
      }),
    );

    const res0 = await testApp.request("/api/inbox");
    expect(res0.status).toBe(200);
    const items0 = (await res0.json()) as InboxItem[];
    const cleanupFailed0 = items0.filter((i) => i.kind === "cleanup_failed");
    expect(cleanupFailed0.length).toBe(0);

    mockTimeMs += 31_000;
    const res31 = await testApp.request("/api/inbox");
    expect(res31.status).toBe(200);
    const items31 = (await res31.json()) as InboxItem[];
    const cleanupFailed31 = items31.filter((i) => i.kind === "cleanup_failed");
    expect(cleanupFailed31.length).toBe(3);

    const countsRes = await testApp.request("/api/inbox/counts");
    expect(countsRes.status).toBe(200);
    const counts = (await countsRes.json()) as {
      open: number;
      byProject: Record<string, number>;
      byKind: Record<string, number>;
    };
    expect(counts.open).toBe(13);
    expect(counts.byKind.cleanup_failed).toBe(3);
  });

  it("af inbox items are computed: zero rows in server DB and regenerates deterministically after wipe with Projector", async () => {
    const initialRes = await apiGet("/inbox");
    expect(initialRes.status).toBe(200);
    const initialItems = initialRes.json as InboxItem[];
    const initialAfItems = initialItems.filter((i) => i.id.startsWith("af:"));
    expect(initialAfItems.length).toBe(10);

    const serverDbRows = server.database.db.select().from(inboxItems).all();
    expect(serverDbRows.length).toBe(0);

    projDb.close();
    await server.close();

    rmSync(homePaths(serverHome).db, { force: true });
    rmSync(projectionDbPath(serverHome), { force: true });
    expect(existsSync(projectionDbPath(serverHome))).toBe(false);

    projDb = new ProjectionDb(projectionDbPath(serverHome));
    const projector = new Projector({
      db: projDb,
      invoke: async (call) => {
        expect(call.argv).toEqual(["status", "--all", "--board"]);
        return {
          code: 0,
          stdout: JSON.stringify(testSnapshot),
          stderr: "",
          timedOut: false,
        };
      },
      cwd: serverHome,
    });
    await projector.refresh();

    server = await startInboxServer();

    const secondRes = await apiGet("/inbox");
    expect(secondRes.status).toBe(200);
    const secondItems = secondRes.json as InboxItem[];
    const secondAfItems = secondItems.filter((i) => i.id.startsWith("af:"));
    expect(secondAfItems.length).toBe(10);
    expect(secondAfItems.map((i) => i.id).sort()).toEqual(initialAfItems.map((i) => i.id).sort());

    const rebuiltDbRows = server.database.db.select().from(inboxItems).all();
    expect(rebuiltDbRows.length).toBe(0);
  });

  it("merges CodeDen session items and computed af items seamlessly", async () => {
    server.services.inbox.put({
      id: "cd-tool-approval",
      kind: "approval",
      status: "open",
      priority: "high",
      notify: "needs_you",
      title: "Approve bash command",
      body: "rm -rf build",
      projectId: "proj-1",
      sessionId: "session-codeden-1",
      threadId: "thread-1",
      itemId: "item-appr-1",
      requestId: "req-tool-1",
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
      resolvedAt: null,
      resolution: null,
    });

    server.services.inbox.put({
      id: "cd-user-question",
      kind: "question",
      status: "open",
      priority: "normal",
      notify: "needs_you",
      title: "Confirm port",
      body: "Should port be 8080?",
      projectId: "proj-1",
      sessionId: "session-codeden-1",
      threadId: "thread-1",
      itemId: "item-q-1",
      requestId: "req-q-1",
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
      resolvedAt: null,
      resolution: null,
    });

    const res = await apiGet("/inbox");
    expect(res.status).toBe(200);
    const items = res.json as InboxItem[];

    const cdItems = items.filter((i) => !i.id.startsWith("af:"));
    const afItems = items.filter((i) => i.id.startsWith("af:"));

    expect(cdItems.length).toBe(2);
    expect(afItems.length).toBe(10);
    expect(items.length).toBe(12);

    const countsRes = await apiGet("/inbox/counts");
    expect(countsRes.status).toBe(200);
    const counts = countsRes.json as {
      open: number;
      byProject: Record<string, number>;
      byKind: Record<string, number>;
    };
    expect(counts.open).toBe(12);
    expect(counts.byProject["proj-1"]).toBe(12);
    expect(counts.byKind.approval).toBe(3);
    expect(counts.byKind.question).toBe(3);
    expect(counts.byKind.spec_approval).toBe(3);
    expect(counts.byKind.run_failed).toBe(2);
    expect(counts.byKind.pr_review).toBe(1);

    const singleAf = await apiGet(`/inbox/${afItems[0]?.id}`);
    expect(singleAf.status).toBe(200);
    expect((singleAf.json as InboxItem).id).toBe(afItems[0]?.id);

    const singleCd = await apiGet("/inbox/cd-tool-approval");
    expect(singleCd.status).toBe(200);
    expect((singleCd.json as InboxItem).id).toBe("cd-tool-approval");

    const nonExistent = await apiGet("/inbox/af:nonexistent");
    expect(nonExistent.status).toBe(404);
  });
});
