import { renameSync } from "node:fs";
import { expect, it } from "vitest";
import { resetAfInboxState } from "../../src/af/inbox";
import { type AfBoardProjectEntry, ProjectionDb } from "../../src/af/projection-db";
import { createPrObserverFixture } from "./pr-observer-fixture";
import {
  applyProjects,
  boardProjectEntry,
  type InboxClient,
  type InboxServer,
  rebuildTransports,
  startInboxServer,
} from "./pr-observer-rebuild-support";

it.each(rebuildTransports)(
  "%s publishes a new PR outage through a full rebuild",
  async (transport) => {
    const fx = createPrObserverFixture();
    const pr = boardProjectEntry(fx, "PR_OPEN");
    const approval = boardProjectEntry(fx, "NEEDS_YOU", "existing-approval");
    const unverified = boardProjectEntry(fx, "NEEDS_YOU");
    const outageId = `af:${pr.id}:c1:run-1:pr_unreachable`;
    const approvalId = `af:${approval.id}:c1:approval`;
    const startedAt = fx.simulatedTime;
    let server: InboxServer | undefined;
    const clients: InboxClient[] = [];

    try {
      applyProjects(fx.projDb, pr, approval);
      server = await startInboxServer(transport, fx, fx.projDb);
      const client = await server.connect();
      clients.push(client);
      fx.httpConfig = { status: 503 };
      await server.prObserver.tick();
      expect(server.prObserver.getPollState(pr.id, "run-1")?.firstFailureAt).toBe(startedAt);
      const initial = await server.snapshot();
      expect(initial.inbox.map(({ id }) => id)).toEqual([approvalId]);

      renameSync(fx.projDb.dbPath, `${fx.projDb.dbPath}.before-rebuild`);
      expect(() => applyProjects(fx.projDb, unverified, pr, { ...approval, id: "" })).toThrow(
        /duplicate project id/,
      );
      expect(fx.projDb.getStats().rebuildCount).toBe(1);
      expect(fx.projDb.needsRebuildSnapshot()).toBe(true);
      expect(fx.projDb.getCard(pr.id, "c1")?.card_state).toBe("NEEDS_YOU");
      expect(fx.projDb.canReadProjectSnapshot(pr.id)).toBe(false);
      const pending = await server.connect();
      clients.push(pending);

      fx.simulatedTime = startedAt + 600_000;
      await server.prObserver.tick();
      const atThreshold = await server.snapshot();
      expect(atThreshold.inbox).toEqual(initial.inbox);
      expect(atThreshold.afInboxVersion).toBeUndefined();
      expect(await client.inboxes()).toHaveLength(1);
      expect(await pending.inboxes()).toEqual([]);
      await server.expectCount(1);

      fx.simulatedTime += 1;
      const beyondThreshold = await server.snapshot();
      expect(beyondThreshold.inbox.map(({ id }) => id).sort()).toEqual([approvalId, outageId]);
      expect(beyondThreshold.afInboxVersion).toMatchObject({
        serverId: initial.afInboxVersion?.serverId,
      });
      await server.expectCount(2);
      await server.prObserver.tick();
      const messages = await client.inboxes();
      expect(messages).toHaveLength(2);
      expect(await pending.inboxes()).toEqual([messages[1]]);
      expect(messages[1]?.items).toEqual(beyondThreshold.inbox);
      expect(messages[1]?.afInboxVersion?.revision).toBeGreaterThan(
        beyondThreshold.afInboxVersion?.revision ?? 0,
      );
      expect(fx.projDb.needsRebuildSnapshot()).toBe(true);
      expect(fx.httpRequests).toHaveLength(1);
      expect(fx.invokerCalls).toEqual([]);

      applyProjects(fx.projDb);
      const removed = await server.snapshot();
      expect(removed.inbox).toEqual([]);
      expect((await client.inboxes()).at(-1)?.items).toEqual(removed.inbox);
      await server.expectCount(0);
    } finally {
      for (const client of clients) client.close();
      await server?.close();
      fx.close();
    }
  },
);

it.each(rebuildTransports)(
  "%s keeps incomplete stored rows unverified on restart",
  async (transport) => {
    const fx = createPrObserverFixture();
    const verified = boardProjectEntry(fx, "NEEDS_YOU", "verified");
    const candidate = boardProjectEntry(fx, "NEEDS_YOU");
    const unverified: AfBoardProjectEntry = {
      ...candidate,
      board: {
        ...candidate.board,
        runs: [
          {
            run: "run-1",
            desired: "live",
            intent_pending: false,
            origin: "card:c1",
            request_id: "req-1",
            attempt: null,
            waiting_on: "human_approval",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "NEEDS_YOU",
            actions: [
              { op: "approve", label: "Approve change", argv: ["continue", "--run", "run-1"] },
            ],
          },
        ],
      },
    };
    const conflicting = boardProjectEntry(fx, "PR_OPEN");
    const verifiedId = `af:${verified.id}:c1:approval`;
    const unverifiedId = `af:${unverified.id}:c1:approval:0`;
    let reopened: ProjectionDb | undefined;
    let server: InboxServer | undefined;
    let client: InboxClient | undefined;

    try {
      applyProjects(fx.projDb, verified);
      server = await startInboxServer(transport, fx, fx.projDb);
      expect(() => applyProjects(fx.projDb, verified, unverified, conflicting)).toThrow(
        /duplicate project id/,
      );
      expect(fx.projDb.canReadProjectSnapshot(unverified.id)).toBe(false);
      expect((await server.snapshot()).inbox.map(({ id }) => id)).toEqual([verifiedId]);
      const stored = fx.projDb.dumpSnapshot();
      await server.close();
      server = undefined;
      resetAfInboxState();
      const db = new ProjectionDb(fx.projDbPath);
      reopened = db;
      expect(db.dumpSnapshot()).toEqual(stored);
      expect(db.getCard(unverified.id, "c1")?.card_state).toBe("NEEDS_YOU");
      const running = await startInboxServer(transport, fx, db);
      server = running;
      const ws = await running.connect();
      client = ws;
      const assertInbox = async (ids: string[], broadcasts: number) => {
        const snapshot = await running.snapshot();
        expect(snapshot.inbox.map(({ id }) => id).sort()).toEqual(ids);
        const messages = await ws.inboxes();
        expect(messages).toHaveLength(broadcasts);
        expect(messages.at(-1)?.items).toEqual(snapshot.inbox);
        await running.expectCount(ids.length);
      };
      await assertInbox([verifiedId], 1);

      expect(() => applyProjects(db, verified, unverified, conflicting)).toThrow(
        /duplicate project id/,
      );
      await assertInbox([verifiedId], 1);

      applyProjects(db, verified, unverified);
      await assertInbox([unverifiedId, verifiedId], 2);
      applyProjects(db, unverified);
      await assertInbox([unverifiedId], 3);
    } finally {
      client?.close();
      await server?.close();
      reopened?.close();
      fx.close();
    }
  },
);
