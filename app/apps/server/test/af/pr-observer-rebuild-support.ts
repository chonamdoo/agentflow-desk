import { Snapshot } from "@codeden/contracts";
import { expect } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import type {
  AfBoardAllSnapshot,
  AfBoardProjectEntry,
  ProjectionDb,
} from "../../src/af/projection-db";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import { startInProcessServer } from "../support/in-process-server";
import { TestWsClient } from "../support/ws-client";
import { type createPrObserverFixture, PR_SERVER_TOKEN } from "./pr-observer-fixture";

export type RebuildFixture = ReturnType<typeof createPrObserverFixture>;

export const rebuildTransports = ["TCP", "in-process"] as const;

function verifiedSnapshot(db: ProjectionDb): AfBoardAllSnapshot {
  const snap = projectionSnapshot(db, () => {});
  if (!snap) return { schema: "af-board/1", projects: [] };
  return {
    ...snap,
    projects: snap.projects.filter((project) => db.canReadProjectSnapshot(project.id)),
  };
}

export async function startInboxServer(
  transport: (typeof rebuildTransports)[number],
  fx: RebuildFixture,
  db: ProjectionDb,
) {
  const prObserver = new AfPrObserver(
    { db, invoker: fx.fakeAf, fetch: fx.fakeFetch },
    { now: () => fx.simulatedTime },
  );
  const options = {
    port: 0,
    dataDir: fx.tempDir,
    token: PR_SERVER_TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    github: { sync: false },
    projectionDb: db,
    prObserver,
    invoker: fx.startupInvoker({ board: () => verifiedSnapshot(db), once: true }),
  } as const;
  const inProcess = transport === "in-process" ? await startInProcessServer(options) : null;
  const server = inProcess ?? (await (await import("../../src/server")).startServer(options));
  const headers = { authorization: `Bearer ${PR_SERVER_TOKEN}` };
  const request = (path: string) =>
    inProcess
      ? inProcess.request(path, { headers })
      : fetch(new URL(path, server.url), { headers });
  return {
    prObserver,
    close: server.close,
    connect: async () => {
      const client = inProcess
        ? await inProcess.connectWs()
        : await TestWsClient.connect(server.url, PR_SERVER_TOKEN);
      let pingId = 0;
      return {
        close: () => client.close(),
        inboxes: async () => {
          if ("waitFor" in client) {
            const id = String(++pingId);
            client.send({ type: "ping", id });
            await client.waitFor((message) => message.type === "pong" && message.id === id, 10_000);
          }
          return client.messages.filter((message) => message.type === "inbox");
        },
      };
    },
    snapshot: async () => {
      const response = await request("/api/snapshot");
      expect(response.status).toBe(200);
      return Snapshot.parse(await response.json());
    },
    expectCount: async (count: number) => {
      const response = await request("/api/activity");
      expect(response.status).toBe(200);
      expect(await response.json()).toMatchObject({ inbox: count });
    },
  };
}

export function boardProjectEntry(
  fx: RebuildFixture,
  state: string,
  id?: string,
): AfBoardProjectEntry {
  const [entry] = fx.boardSnapshot(state).projects;
  if (!entry) throw new Error("Expected a project board");
  return id === undefined ? entry : { ...entry, id };
}

export function applyProjects(db: ProjectionDb, ...projects: AfBoardProjectEntry[]): void {
  db.applySnapshot({ schema: "af-board/1", projects });
}

export type InboxServer = Awaited<ReturnType<typeof startInboxServer>>;
export type InboxClient = Awaited<ReturnType<InboxServer["connect"]>>;
