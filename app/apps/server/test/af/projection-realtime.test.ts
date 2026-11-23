import { EventEnvelope } from "@codeden/contracts";
import type { WSContext } from "hono/ws";
import { expect, it } from "vitest";
import { presentAfDomainEvents } from "../../src/af/realtime";
import { type Db, openDatabase } from "../../src/db/client";
import { EventStore } from "../../src/events/store";
import { WsHub } from "../../src/realtime/hub";
import { sampleSession } from "../helpers";

it("preserves the unarchive count's original project ID when presenting events after rekey", () => {
  const database = openDatabase(":memory:");
  try {
    const store = new EventStore(database.db);
    const fromId = "legacy-project";
    const toId = "af-a";
    const session = { ...sampleSession, projectId: fromId, scope: { projectId: fromId } };
    const [update, rekey] = store.append([
      {
        type: "session.updated",
        sessionId: session.id,
        payload: { session: { ...session, archivedAt: null } },
      },
      { type: "project.rekeyed", sessionId: null, payload: { fromId, toId } },
    ]);
    const wire = presentAfDomainEvents(store.listAfter(0), null, {
      db: database.db,
      store,
      projects: { list: () => [] },
    }).map((event) => EventEnvelope.parse(event));
    expect(wire).toMatchObject([
      {
        ...update,
        payload: {
          session: { ...session, archivedAt: null, projectId: toId, scope: { projectId: toId } },
          originalProjectId: fromId,
        },
      },
      rekey,
    ]);
  } finally {
    database.close();
  }
});

it("resyncs projection_updated on reconnect subscribe even when headSeq is unchanged", () => {
  const store = {
    headSeq: () => 42,
    subscribe: () => () => {},
    listAfter: () => [],
  } as unknown as EventStore;
  const db = {} as Db;
  const hub = new WsHub(store, db, () => ({
    runner: {
      state: "disconnected",
      runnerId: null,
      version: null,
      providers: [],
      lastError: null,
    },
    runners: [],
  }));

  const sent1: string[] = [];
  const ws1 = {
    readyState: 1,
    send: (data: string) => sent1.push(data),
    close: () => {},
  } as unknown as WSContext;

  const handlers = hub.handlers();
  handlers.onOpen?.({} as never, ws1);
  handlers.onMessage?.({ data: JSON.stringify({ type: "subscribe", fromSeq: 42 }) } as never, ws1);

  hub.broadcastResync("projection_updated");
  expect(sent1.some((msg) => msg.includes('"projection_updated"'))).toBe(true);

  const sent2: string[] = [];
  const ws2 = {
    readyState: 1,
    send: (data: string) => sent2.push(data),
    close: () => {},
  } as unknown as WSContext;

  const reconnectHandlers = hub.handlers();
  reconnectHandlers.onOpen?.({} as never, ws2);
  reconnectHandlers.onMessage?.(
    { data: JSON.stringify({ type: "subscribe", fromSeq: 42 }) } as never,
    ws2,
  );

  expect(sent2.some((msg) => msg.includes('"projection_updated"'))).toBe(true);
  hub.close();
});
