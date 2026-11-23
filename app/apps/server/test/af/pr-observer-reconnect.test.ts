import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import { ProjectionDb } from "../../src/af/projection-db";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import type { AfCall } from "../../src/af/routes-table";
import { type RunningServer, startServer } from "../../src/server";
import { removeTree } from "../support/remove-tree";
import { TestWsClient } from "../support/ws-client";

it("retries the latest inbox only for a reconnect whose open and subscribe reads failed", async () => {
  const home = mkdtempSync(join(tmpdir(), "af-pr-reconnect-"));
  const projectionDb = ProjectionDb.forHome(home);
  const token = "s".repeat(64);
  const project = "project-pr";
  const run = "run-1";
  const outageId = `af:${project}:feature:${run}:pr_unreachable`;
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
    return { code: 0, stdout: "", stderr: "", timedOut: false };
  });
  const prObserver = new AfPrObserver(
    { db: projectionDb, invoker, fetch: fetchPr },
    { now: () => now },
  );
  const clients: TestWsClient[] = [];
  let server: RunningServer | undefined;
  const tick = async (at: number) => {
    now = at;
    await prObserver.tick();
  };
  const inboxes = (ws: TestWsClient) => ws.messages.filter((message) => message.type === "inbox");
  const ping = (ws: TestWsClient, id: string) => {
    ws.send({ type: "ping", id });
    return ws.waitFor((message) => message.type === "pong" && message.id === id, 10_000);
  };

  try {
    projectionDb.applySnapshot({
      schema: "af-board/1",
      projects: [
        {
          id: project,
          path: home,
          board: {
            cards: [
              {
                key: "feature",
                title: "Feature",
                origin: "card:feature",
                provider: null,
                host: null,
                request_id: null,
                run,
                card_state: "PR_OPEN",
              },
            ],
            runs: [],
            prs: [
              { run, sha: "abc123", url: "https://github.com/acme/widgets/pull/42", merged: false },
            ],
          },
        },
      ],
    });
    const running = await startServer({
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
    });
    server = running;
    const connect = async () => {
      const ws = await TestWsClient.connect(running.url, token);
      clients.push(ws);
      return ws;
    };

    const original = await connect();
    for (const at of [0, 60_000, 180_000, 420_000, 600_001]) await tick(at);
    await ping(original, "outage");
    expect(inboxes(original).at(-1)?.items).toMatchObject([{ id: outageId }]);
    await original.disconnect();

    healthy = true;
    await tick(900_000);
    expect(fetchPr).toHaveBeenCalledTimes(5);
    expect(prObserver.getPollState(project, run)?.firstFailureAt).toBeUndefined();

    const synced = await connect();
    await ping(synced, "synced");
    const syncedInboxes = inboxes(synced);
    expect(syncedInboxes).toMatchObject([{ items: [] }]);

    const denyRead = vi.fn(() => {
      throw Object.assign(new Error("inbox projection read denied"), { code: "EACCES" });
    });
    vi.spyOn(projectionDb, "getCards")
      .mockImplementationOnce(denyRead)
      .mockImplementationOnce(denyRead);
    const reconnected = await connect();
    await ping(reconnected, "open");
    expect(denyRead).toHaveBeenCalledTimes(1);
    reconnected.send({ type: "subscribe", fromSeq: running.store.headSeq(), agentEvents: false });
    await ping(reconnected, "subscribe");
    expect(denyRead).toHaveBeenCalledTimes(2);
    expect(inboxes(reconnected)).toEqual([]);

    await tick(960_000);
    await ping(reconnected, "poll");
    await ping(synced, "poll");
    const recovered = inboxes(reconnected);
    expect(recovered).toMatchObject([{ items: [], afInboxVersion: expect.any(Object) }]);
    expect(inboxes(synced)).toEqual(syncedInboxes);

    await tick(1_020_000);
    await ping(reconnected, "next-poll");
    await ping(synced, "next-poll");
    expect(inboxes(reconnected)).toEqual(recovered);
    expect(inboxes(synced)).toEqual(syncedInboxes);
  } finally {
    for (const ws of clients) ws.close();
    await server?.close();
    projectionDb.close();
    await removeTree(home);
  }
});
