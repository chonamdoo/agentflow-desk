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
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import type { AfCall } from "../../src/af/routes-table";
import type { RunningServer } from "../../src/server";
import { startInProcessServer } from "../support/in-process-server";
import { removeTree } from "../support/remove-tree";
import { TestWsClient } from "../support/ws-client";
import { createPrObserverFixture, PR_SERVER_TOKEN } from "./pr-observer-fixture";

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
    let startupBoardServed = false;
    const invoker = vi.fn(async (call: AfCall) => {
      if (call.argv.includes("--watch")) return new Promise<never>(() => {});
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "doctor") {
        return { code: 0, stdout: '{"doctor":{"scope":{}}}', stderr: "", timedOut: false };
      }
      if (call.argv[0] === "status" && call.argv.includes("--board") && !startupBoardServed) {
        startupBoardServed = true;
        return {
          code: 0,
          stdout: JSON.stringify(projectionSnapshot(projectionDb, () => {})),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 1, stdout: "", stderr: "unavailable", timedOut: false };
    });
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
            ...(cardState === "WORKING" ? { worktree: join(home, `wt-${id}`) } : {}),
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

it.each(["TCP", "in-process"])(
  "publishes a new GitHub outage over %s while its project board is unverified",
  async (transport) => {
    const fx = createPrObserverFixture();
    const [b] = fx.boardSnapshot("PR_OPEN").projects;
    if (!b) throw new Error("Expected a PR project");
    const a = { ...b, id: "healthy-project" };
    const withState = (project: AfBoardProjectEntry, cardState: string): AfBoardProjectEntry => ({
      ...project,
      board: {
        ...project.board,
        cards: project.board.cards.map((card) => ({ ...card, card_state: cardState })),
      },
    });
    const apply = (...projects: AfBoardProjectEntry[]) =>
      fx.projDb.applySnapshot({ schema: "af-board/1", projects });
    const observer = new AfPrObserver(
      { db: fx.projDb, invoker: fx.fakeAf, fetch: fx.fakeFetch },
      { now: () => fx.simulatedTime },
    );
    const startedAt = fx.simulatedTime;
    const outageId = `af:${b.id}:c1:run-1:pr_unreachable`;
    const approvalA = `af:${a.id}:c1:approval`;
    let server: RunningServer | undefined;
    let closeClient: (() => void) | undefined;

    try {
      apply(withState(a, "WORKING"), b);
      const options = {
        port: 0,
        dataDir: fx.tempDir,
        token: PR_SERVER_TOKEN,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        github: { sync: false },
        projectionDb: fx.projDb,
        prObserver: observer,
        invoker: fx.startupInvoker({
          board: () => projectionSnapshot(fx.projDb, () => {}),
          once: true,
        }),
      } as const;
      const inProcess = transport === "in-process" ? await startInProcessServer(options) : null;
      const running = inProcess ?? (await (await import("../../src/server")).startServer(options));
      server = running;
      const client = inProcess
        ? await inProcess.connectWs()
        : await TestWsClient.connect(running.url, PR_SERVER_TOKEN);
      closeClient = () => client.close();
      const headers = { authorization: `Bearer ${PR_SERVER_TOKEN}` };
      const request = (path: string) =>
        inProcess
          ? inProcess.request(path, { headers })
          : fetch(new URL(path, running.url), { headers });
      const ids = (items: Snapshot["inbox"]) => items.map(({ id }) => id).sort();
      const expectInbox = async (phase: string, expected: string[], broadcasts: number) => {
        if ("waitFor" in client) {
          client.send({ type: "ping", id: phase });
          await client.waitFor(
            (message) => message.type === "pong" && message.id === phase,
            10_000,
          );
        }
        const messages = client.messages.filter((message) => message.type === "inbox");
        expect(messages).toHaveLength(broadcasts);
        const latest = messages.at(-1);
        if (!latest?.afInboxVersion) throw new Error("Expected a versioned WS inbox");
        expect(ids(latest.items)).toEqual(expected);
        const response = await request("/api/snapshot");
        expect(response.status).toBe(200);
        const snapshot = Snapshot.parse(await response.json());
        expect(snapshot.inbox).toEqual(latest.items);
        expect(snapshot.afInboxVersion?.serverId).toBe(latest.afInboxVersion.serverId);
        expect(snapshot.afInboxVersion?.revision).toBeGreaterThan(latest.afInboxVersion.revision);
        const activity = await request("/api/activity");
        expect(activity.status).toBe(200);
        expect(await activity.json()).toMatchObject({ inbox: expected.length });
      };

      fx.httpConfig = { status: 503 };
      await observer.tick();
      expect(observer.getPollState(b.id, "run-1")?.firstFailureAt).toBe(startedAt);
      await expectInbox("first failure", [], 1);

      const needsApproval = withState(a, "NEEDS_YOU");
      const staleApproval = withState(b, "NEEDS_YOU");
      const originalCard = fx.projDb.getCard(b.id, "c1");
      expect(originalCard?.card_state).toBe("PR_OPEN");
      fx.simulatedTime = startedAt + 60_000;
      expect(() => apply(needsApproval, staleApproval, b)).toThrow(/duplicate project id/);
      expect(fx.projDb.hasAuthoritativeProject(a.id)).toBe(true);
      expect(fx.projDb.hasAuthoritativeProject(b.id)).toBe(false);
      expect(fx.projDb.getCard(b.id, "c1")).toEqual(originalCard);
      await expectInbox("partial refresh", [approvalA], 2);

      fx.simulatedTime = startedAt + 600_000;
      await observer.tick();
      await expectInbox("ten minutes", [approvalA], 2);

      fx.simulatedTime += 1;
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(1);
      expect(fx.projDb.hasAuthoritativeProject(b.id)).toBe(false);
      expect(observer.getPollState(b.id, "run-1")?.inboxRaised).toBe(true);
      await expectInbox("past threshold", [approvalA, outageId], 3);

      fx.httpConfig = {};
      apply(needsApproval, b);
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(2);
      expect(observer.getPollState(b.id, "run-1")?.firstFailureAt).toBeUndefined();
      await expectInbox("recovered", [approvalA], 4);
    } finally {
      closeClient?.();
      await server?.close();
      fx.close();
    }
  },
);
