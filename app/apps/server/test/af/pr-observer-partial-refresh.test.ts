import { mkdtempSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import {
  type AfBoardProjectEntry,
  ProjectionDb,
  SnapshotValidationError,
} from "../../src/af/projection-db";
import type { RunningServer } from "../../src/server";
import { startInProcessServer } from "../support/in-process-server";
import { removeTree } from "../support/remove-tree";
import { TestWsClient } from "../support/ws-client";

it.each([
  { transport: "TCP", refresh: "first rebuild" },
  { transport: "TCP", refresh: "later partial refresh" },
  { transport: "in-process", refresh: "first rebuild" },
  { transport: "in-process", refresh: "later partial refresh" },
])(
  "publishes healthy project changes over $transport during $refresh",
  async ({ transport, refresh }) => {
    const home = mkdtempSync(join(tmpdir(), "af-pr-partial-"));
    const projectionDb = ProjectionDb.forHome(home);
    const token = "s".repeat(64);
    const headers = { authorization: `Bearer ${token}` };
    const run = "run-1";
    const outageId = `af:a:feature:${run}:pr_unreachable`;
    const approvalA = "af:a:feature:approval:0";
    const approvalB = "af:b:feature:approval:0";
    let now = 0;
    let healthy = false;
    const fetchPr = vi.fn(async () =>
      healthy
        ? Response.json({ number: 42, state: "open", merged: false })
        : new Response(null, { status: 503 }),
    );
    const invoker = vi.fn(async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }));
    const prObserver = new AfPrObserver(
      { db: projectionDb, invoker, fetch: fetchPr },
      { now: () => now },
    );
    const project = (id: string, cardState: string): AfBoardProjectEntry => ({
      id,
      path: home,
      board: {
        runs: [
          {
            run,
            desired: "live",
            intent_pending: false,
            origin: "card:feature",
            request_id: null,
            attempt: null,
            waiting_on: cardState === "NEEDS_YOU" ? "human_approval" : "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: cardState,
            actions:
              cardState === "NEEDS_YOU"
                ? [{ op: "approve", label: `Approve ${id}`, argv: ["continue", "--run", run] }]
                : [],
          },
        ],
        cards: [
          {
            key: "feature",
            title: `Feature ${id}`,
            origin: "card:feature",
            provider: null,
            host: null,
            request_id: null,
            run,
            card_state: cardState,
          },
        ],
        prs: [
          { run, sha: "abc123", url: "https://github.com/acme/widgets/pull/42", merged: false },
        ],
      },
    });
    const apply = (...projects: AfBoardProjectEntry[]) =>
      projectionDb.applySnapshot({ schema: "af-board/1", projects });
    const a = project("a", "PR_OPEN");
    const b = project("b", "NEEDS_YOU");
    const invalidB = {
      ...b,
      board: { ...b.board, cards: b.board.cards.map((card) => ({ ...card, key: "" })) },
    };
    const unidentifiedProject = { ...invalidB, id: "" };
    let server: RunningServer | undefined;
    let closeClient: (() => void) | undefined;

    try {
      apply(a, b);
      const options = {
        port: 0,
        dataDir: home,
        token,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        github: { sync: false },
        projectionDb,
        prObserver,
        invoker,
      } as const;
      const inProcess = transport === "in-process" ? await startInProcessServer(options) : null;
      const running = inProcess ?? (await (await import("../../src/server")).startServer(options));
      server = running;
      const ws = inProcess
        ? await inProcess.connectWs()
        : await TestWsClient.connect(running.url, token);
      closeClient = () => ws.close();
      const inboxes = () => ws.messages.filter((message) => message.type === "inbox");
      const ids = (items: Snapshot["inbox"]) => items.map(({ id }) => id).sort();
      const request = (path: string) =>
        inProcess
          ? inProcess.request(path, { headers })
          : fetch(new URL(path, running.url), { headers });
      let pingId = 0;
      const flush = async () => {
        if ("waitFor" in ws) {
          const id = String(++pingId);
          ws.send({ type: "ping", id });
          await ws.waitFor((message) => message.type === "pong" && message.id === id, 10_000);
        }
      };
      const readSnapshot = async () => {
        const response = await request("/api/snapshot");
        expect(response.status).toBe(200);
        return Snapshot.parse(await response.json());
      };
      const expectInbox = async (expectedIds: string[], broadcasts: number) => {
        await flush();
        expect(inboxes()).toHaveLength(broadcasts);
        const message = inboxes().at(-1);
        if (!message?.afInboxVersion) throw new Error("Expected a versioned WS inbox");
        expect(ids(message.items)).toEqual(expectedIds);
        const snapshot = await readSnapshot();
        expect(ids(snapshot.inbox)).toEqual(expectedIds);
        expect(snapshot.afInboxVersion?.serverId).toBe(message.afInboxVersion.serverId);
        expect(snapshot.afInboxVersion?.revision).toBeGreaterThan(message.afInboxVersion.revision);
        return message;
      };
      const expectActivityCount = async (count: number) => {
        const activity = await request("/api/activity");
        expect(activity.status).toBe(200);
        expect(await activity.json()).toMatchObject({ inbox: count });
      };

      for (const at of [0, 60_000, 180_000, 420_000, 600_001]) {
        now = at;
        await prObserver.tick();
      }
      await expectInbox([outageId, approvalB], 2);
      const originalApproval = (await readSnapshot()).inbox.find(({ id }) => id === approvalB);
      expect(originalApproval).toMatchObject({ kind: "approval", title: "Approve b" });

      renameSync(projectionDb.dbPath, `${projectionDb.dbPath}.before-rebuild`);
      const rebuilding = await readSnapshot();
      expect(projectionDb.getStats().rebuildCount).toBe(1);
      expect(ids(rebuilding.inbox)).toEqual([outageId, approvalB]);
      expect(rebuilding.afInboxVersion).toBeUndefined();
      expect(() => apply(unidentifiedProject)).toThrow(SnapshotValidationError);
      const unavailable = await readSnapshot();
      expect(unavailable.inbox).toEqual(rebuilding.inbox);
      expect(unavailable.afInboxVersion).toBeUndefined();
      await expectActivityCount(2);
      await flush();
      expect(inboxes()).toHaveLength(2);
      if (refresh === "later partial refresh") apply(a, b);

      expect(() => apply(a, invalidB)).toThrow(SnapshotValidationError);
      expect(projectionDb.hasAuthoritativeProject("a")).toBe(true);
      expect(projectionDb.hasAuthoritativeProject("b")).toBe(false);
      expect(projectionDb.getCard("a", "feature")?.card_state).toBe("PR_OPEN");
      expect(projectionDb.getCard("b", "feature")?.card_state).toBe(
        refresh === "first rebuild" ? undefined : "NEEDS_YOU",
      );
      healthy = true;
      now = 900_000;
      await prObserver.tick();
      expect(fetchPr).toHaveBeenCalledTimes(5);
      expect(prObserver.getPollState("a", run)?.firstFailureAt).toBeUndefined();
      const recovered = await expectInbox([approvalB], 3);
      expect(recovered.items).toEqual([originalApproval]);
      expect((await readSnapshot()).inbox).toEqual([originalApproval]);
      await expectActivityCount(1);

      const needsApproval = project("a", "NEEDS_YOU");
      expect(() => apply(needsApproval, invalidB)).toThrow(SnapshotValidationError);
      await prObserver.tick();
      await expectInbox([approvalA, approvalB], 4);

      expect(() => apply(needsApproval, unidentifiedProject)).toThrow(SnapshotValidationError);
      expect(projectionDb.hasAuthoritativeProject("b")).toBe(false);
      await expectInbox([approvalA, approvalB], 4);
      await expectActivityCount(2);

      if (refresh === "first rebuild") {
        apply(needsApproval, project("b", "WORKING"));
      } else {
        expect(() => apply(needsApproval, { ...invalidB, id: "c" })).toThrow(
          SnapshotValidationError,
        );
        expect(projectionDb.getCard("b", "feature")).toBeNull();
      }
      expect(projectionDb.hasAuthoritativeProject("b")).toBe(true);
      await expectInbox([approvalA], 5);
      await expectActivityCount(1);
    } finally {
      closeClient?.();
      await server?.close();
      projectionDb.close();
      await removeTree(home);
    }
  },
);
