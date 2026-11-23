import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SQLInputValue } from "node:sqlite";
import { agentEventToNewEvent, type NewEvent, SessionSnapshot } from "@codeden/contracts";
import { drizzle } from "drizzle-orm/node-sqlite";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type RunningServer, startServer } from "../src";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { ArtifactService } from "../src/services/artifacts";
import { sessionSnapshot } from "../src/services/sessions/snapshot";
import { sampleSessionEvent } from "./helpers";
import { removeTree } from "./support/remove-tree";

const TOKEN = "t".repeat(64);
const auth = { authorization: `Bearer ${TOKEN}` };
let home: string;
let server: RunningServer;

async function startSnapshotServer() {
  home = mkdtempSync(join(tmpdir(), "codeden-snapshot-size-"));
  server = await startServer({
    port: 0,
    dataDir: home,
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
  });
}

async function stopSnapshotServer() {
  await server.close();
  await removeTree(home);
}

const a = (e: Parameters<typeof agentEventToNewEvent>[1]) => agentEventToNewEvent("s1", e);

/** Session s1 with root thread t1 and no turns yet. */
function seedSession(store = server.store) {
  store.append(sampleSessionEvent().slice(0, 2));
}

/** Root turn `u<n>`: a message and a reply (`in-<n>`, `out-<n>`). */
function rootTurn(n: number, reply = `Reply ${n}`, store = server.store) {
  const turnId = `u${n}`;
  store.append([
    a({ type: "turn.started", threadId: "t1", turnId }),
    a({
      type: "item.completed",
      threadId: "t1",
      turnId,
      item: {
        id: `in-${n}`,
        kind: "user_message",
        status: "completed",
        input: { text: `Message ${n}`, attachments: [] },
      },
    }),
    a({
      type: "item.completed",
      threadId: "t1",
      turnId,
      item: { id: `out-${n}`, kind: "assistant_message", status: "completed", text: reply },
    }),
    a({ type: "turn.completed", threadId: "t1", turnId }),
  ]);
}

/** Root turn `u<n>` that runs a subagent (card `sub-<n>`, thread `c<n>`, its item `c<n>-msg`). */
function subagentTurn(n: number, store = server.store) {
  const turnId = `u${n}`;
  const child = `c${n}`;
  const card = {
    id: `sub-${n}`,
    kind: "subagent" as const,
    childThreadId: child,
    agentType: "reviewer",
  };
  store.append([
    a({ type: "turn.started", threadId: "t1", turnId }),
    a({
      type: "thread.started",
      thread: { id: child, parentThreadId: "t1", parentItemId: card.id, agentType: "reviewer" },
    }),
    a({ type: "item.started", threadId: "t1", turnId, item: { ...card, status: "in_progress" } }),
    a({ type: "turn.started", threadId: child, turnId: `${child}-turn` }),
    a({
      type: "item.completed",
      threadId: child,
      turnId: `${child}-turn`,
      item: { id: `${child}-msg`, kind: "assistant_message", status: "completed", text: "Done" },
    }),
    a({ type: "turn.completed", threadId: child, turnId: `${child}-turn` }),
    a({ type: "item.completed", threadId: "t1", turnId, item: { ...card, status: "completed" } }),
    a({ type: "turn.completed", threadId: "t1", turnId }),
  ]);
}

async function snapshot(query = "") {
  const res = await fetch(`${server.url}/api/sessions/s1/snapshot${query}`, { headers: auth });
  const body = await res.text();
  return { status: res.status, bytes: Buffer.byteLength(body), body: JSON.parse(body) as unknown };
}

const parse = (v: unknown) => SessionSnapshot.parse(v);
const itemIds = (snap: SessionSnapshot) => snap.items.map((r) => r.item.id);
/** Turn ids, sorted: a root turn and its subagent's can start in the same millisecond. */
const turnIds = (snap: SessionSnapshot) => snap.turns.map((t) => t.id).sort();

describe("opening a long-lived session (#321)", () => {
  beforeEach(startSnapshotServer);
  afterEach(stopSnapshotServer);

  it("loads a page of the latest transcript, not every item the session ever had", async () => {
    seedSession();
    const turns = 1_000;
    for (let n = 0; n < turns; n++) rootTurn(n, "x".repeat(1_000));
    // What the transcript view asks for: the latest turns.
    const page = await snapshot("?turns=20");
    expect(page.status).toBe(200);
    const snap = parse(page.body);
    // The latest turn is there to show...
    expect(snap.items.some((r) => r.item.id === `out-${turns - 1}`)).toBe(true);
    // ...but the response is bounded: a page, not the whole history, so it stops growing with
    // every turn, and it says how much is left before it.
    expect.soft(snap.items.length).toBeLessThanOrEqual(500);
    expect.soft(page.bytes).toBeLessThan(1_000_000);
    expect(snap.earlierTurns).toBe(turns - 20);
    const link = await snapshot("?turns=20&item=out-0");
    const focused = parse(link.body);
    expect(focused.turns).toEqual(snap.turns);
    expect(focused.focused?.turns.map((t) => t.id)).toEqual(["u0"]);
    expect(focused.focused?.items.map((item) => item.item.id)).toContain("out-0");
    expect(link.bytes).toBeLessThan(page.bytes + 8_000);
    // The whole-session form stays available.
    const whole = parse((await snapshot()).body);
    expect(whole.items).toHaveLength(2 * turns);
    expect(whole.earlierTurns).toBe(0);
  });
});

describe("session snapshot by root turns", () => {
  beforeEach(startSnapshotServer);
  afterEach(stopSnapshotServer);

  it("returns the latest turns with their items and the subagent threads they started", async () => {
    seedSession();
    for (let n = 0; n < 6; n++) (n === 1 || n === 4 ? subagentTurn : rootTurn)(n);
    const snap = parse((await snapshot("?turns=2")).body);
    expect(snap.earlierTurns).toBe(4);
    expect(turnIds(snap)).toEqual(["c4-turn", "u4", "u5"]);
    expect(snap.threads.map((t) => t.id).sort()).toEqual(["c4", "t1"]);
    expect(itemIds(snap)).toEqual(["c4-msg", "sub-4", "in-5", "out-5"]);
    // A page larger than the session is the whole thread.
    const all = parse((await snapshot("?turns=50")).body);
    expect(all.earlierTurns).toBe(0);
    expect(all.threads.map((t) => t.id).sort()).toEqual(["c1", "c4", "t1"]);
    expect(all.items).toHaveLength(parse((await snapshot()).body).items.length);
  });

  it("pages back with before, down to the first turn", async () => {
    seedSession();
    for (let n = 0; n < 6; n++) (n === 1 ? subagentTurn : rootTurn)(n);
    const earlier = parse((await snapshot("?turns=2&before=u4")).body);
    expect(turnIds(earlier)).toEqual(["u2", "u3"]);
    expect(itemIds(earlier)).toEqual(["in-2", "out-2", "in-3", "out-3"]);
    expect(earlier.earlierTurns).toBe(2);
    const first = parse((await snapshot("?turns=2&before=u2")).body);
    expect(turnIds(first)).toEqual(["c1-turn", "u0", "u1"]);
    expect(first.threads.map((t) => t.id).sort()).toEqual(["c1", "t1"]);
    expect(first.earlierTurns).toBe(0);
    const missing = await snapshot("?turns=2&before=nope");
    expect(missing.status).toBe(404);
    expect(missing.body).toMatchObject({ error: { code: "turn_not_found" } });
  });

  it("pages tied start timestamps in insertion order without a gap or duplicate", async () => {
    seedSession();
    for (const id of [9, 2, 12, 1, 4]) rootTurn(id);
    server.database.client.exec("UPDATE turns SET started_at = '2026-11-21T12:00:00.000Z'");
    const latest = parse((await snapshot("?turns=2")).body);
    const earlier = parse((await snapshot("?turns=2&before=u1")).body);
    const first = parse((await snapshot("?turns=2&before=u2")).body);
    expect(latest.turns.map((t) => t.id)).toEqual(["u1", "u4"]);
    expect(earlier.turns.map((t) => t.id)).toEqual(["u2", "u12"]);
    expect(first.turns.map((t) => t.id)).toEqual(["u9"]);
    expect([latest.earlierTurns, earlier.earlierTurns, first.earlierTurns]).toEqual([3, 1, 0]);
    const ordered = [...first.turns, ...earlier.turns, ...latest.turns].map((t) => t.rowId);
    expect(ordered).toEqual([1, 2, 3, 4, 5]);
  });

  it("returns bounded earlier-page availability without counting the remaining range", async () => {
    seedSession();
    for (let n = 0; n < 6; n++) rootTurn(n);
    const prepare = vi.spyOn(server.database.client, "prepare");
    try {
      const latest = parse((await snapshot("?turns=2&countEarlier=false")).body);
      const middle = parse((await snapshot("?turns=2&countEarlier=false&before=u4")).body);
      const earliest = parse((await snapshot("?turns=2&countEarlier=false&before=u2")).body);
      expect([latest.hasMoreTurns, middle.hasMoreTurns, earliest.hasMoreTurns]).toEqual([
        true,
        true,
        false,
      ]);
      expect([latest.earlierTurns, middle.earlierTurns, earliest.earlierTurns]).toEqual([0, 0, 0]);
      expect(prepare.mock.calls.some(([sql]) => /count\(\*\).*from "turns"/i.test(sql))).toBe(
        false,
      );
    } finally {
      prepare.mockRestore();
    }
  });

  it("returns the latest page and only the owning root turn for an older item", async () => {
    seedSession();
    for (let n = 0; n < 8; n++) (n === 2 ? subagentTurn : rootTurn)(n);
    const hit = parse((await snapshot("?turns=3&item=out-4")).body);
    expect(hit.turns.map((t) => t.id)).toEqual(["u5", "u6", "u7"]);
    expect(hit.earlierTurns).toBe(5);
    expect(hit.focused?.turns.map((t) => t.id)).toEqual(["u4"]);
    expect(hit.focused?.items.map((item) => item.item.id)).toContain("out-4");
    const nested = parse((await snapshot("?turns=3&item=c2-msg")).body);
    expect(nested.earlierTurns).toBe(5);
    expect(nested.focused?.items.map((item) => item.item.id)).toContain("c2-msg");
    expect(nested.focused?.turns.map((t) => t.id).sort()).toEqual(["c2-turn", "u2"]);
    // An item that is already in the latest turns, or doesn't exist, changes nothing.
    expect(parse((await snapshot("?turns=3&item=out-7")).body).earlierTurns).toBe(5);
    expect(parse((await snapshot("?turns=3&item=nope")).body).earlierTurns).toBe(5);
    expect(parse((await snapshot("?turns=3&item=out-7")).body).focused).toBeUndefined();
    expect(parse((await snapshot("?turns=3&item=nope")).body).focused).toBeUndefined();
  });

  it("resolves focused turns for older card-linked child items when ThreadInfo omits parentItemId", async () => {
    const mem = openDatabase(":memory:");
    try {
      const memStore = new EventStore(mem.db);
      const memArtifacts = new ArtifactService(mem.db, memStore, home);
      const deps = { db: mem.db, store: memStore, artifacts: memArtifacts };
      const [created, rootThread] = sampleSessionEvent();
      const emit = (e: Parameters<typeof agentEventToNewEvent>[1]) => agentEventToNewEvent("s1", e);
      const emitAll = (events: NewEvent[]) => {
        memStore.append(events);
        server.store.append(events);
      };
      emitAll([created as NewEvent, rootThread as NewEvent]);
      emitAll([
        emit({ type: "turn.started", threadId: "t1", turnId: "u1" }),
        emit({
          type: "thread.started",
          thread: { id: "c1", parentThreadId: "t1", agentType: "reviewer" },
        }),
        emit({
          type: "item.completed",
          threadId: "t1",
          turnId: "u1",
          item: {
            id: "card-1",
            kind: "subagent",
            status: "completed",
            childThreadId: "c1",
            agentType: "reviewer",
          },
        }),
        emit({ type: "turn.started", threadId: "c1", turnId: "c1-turn" }),
        emit({
          type: "item.completed",
          threadId: "c1",
          turnId: "c1-turn",
          item: {
            id: "c1-msg",
            kind: "assistant_message",
            status: "completed",
            text: "Card-linked child message",
          },
        }),
        emit({
          type: "thread.started",
          thread: { id: "c2", parentThreadId: "c1", agentType: "explorer" },
        }),
        emit({
          type: "item.completed",
          threadId: "c1",
          turnId: "c1-turn",
          item: {
            id: "card-2",
            kind: "subagent",
            status: "completed",
            childThreadId: "c2",
            agentType: "explorer",
          },
        }),
        emit({ type: "turn.started", threadId: "c2", turnId: "c2-turn" }),
        emit({
          type: "item.completed",
          threadId: "c2",
          turnId: "c2-turn",
          item: {
            id: "c2-msg",
            kind: "assistant_message",
            status: "completed",
            text: "Nested card-linked child message",
          },
        }),
        emit({ type: "turn.completed", threadId: "c2", turnId: "c2-turn" }),
        emit({ type: "turn.completed", threadId: "c1", turnId: "c1-turn" }),
        emit({ type: "turn.completed", threadId: "t1", turnId: "u1" }),
      ]);
      for (const n of [2, 3, 4]) {
        const turnId = `u${n}`;
        emitAll([
          emit({ type: "turn.started", threadId: "t1", turnId }),
          emit({
            type: "item.completed",
            threadId: "t1",
            turnId,
            item: {
              id: `out-${n}`,
              kind: "assistant_message",
              status: "completed",
              text: `Reply ${n}`,
            },
          }),
          emit({ type: "turn.completed", threadId: "t1", turnId }),
        ]);
      }

      const directChild = SessionSnapshot.parse(
        sessionSnapshot(deps, "s1", { turns: 2, countEarlier: false, item: "c1-msg" }),
      );
      expect(directChild.focused?.turns.map((t) => t.id).sort()).toEqual([
        "c1-turn",
        "c2-turn",
        "u1",
      ]);
      expect(directChild.focused?.threads.map((t) => t.id).sort()).toEqual(["c1", "c2", "t1"]);
      expect(directChild.focused?.items.map((entry) => entry.item.id)).toContain("c1-msg");

      const nestedChild = SessionSnapshot.parse(
        sessionSnapshot(deps, "s1", { turns: 2, countEarlier: false, item: "c2-msg" }),
      );
      expect(nestedChild.focused?.turns.map((t) => t.id).sort()).toEqual([
        "c1-turn",
        "c2-turn",
        "u1",
      ]);
      expect(nestedChild.focused?.threads.map((t) => t.id).sort()).toEqual(["c1", "c2", "t1"]);
      expect(nestedChild.focused?.items.map((entry) => entry.item.id)).toContain("c2-msg");

      const httpSnap = parse((await snapshot("?turns=2&countEarlier=false&item=c2-msg")).body);
      expect(httpSnap.focused?.turns.map((t) => t.id).sort()).toEqual(["c1-turn", "c2-turn", "u1"]);
      expect(httpSnap.focused?.items.map((entry) => entry.item.id)).toContain("c2-msg");
    } finally {
      mem.close();
    }
  });

  it("seeks tied-timestamp pages with bounded index range and no count(*) when countEarlier=false", async () => {
    seedSession();
    const total = 2_000;
    const insertTurn = server.database.client.prepare(
      "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?, ?, ?, ?, ?)",
    );
    server.database.client.exec("BEGIN");
    try {
      for (let i = 1; i <= total; i++) {
        insertTurn.run("s1", `u${i}`, "t1", "completed", "2026-11-21T12:00:00.000Z");
      }
      server.database.client.exec("COMMIT");
    } catch (error) {
      server.database.client.exec("ROLLBACK");
      throw error;
    }

    const prepare = vi.spyOn(server.database.client, "prepare");
    try {
      const page = parse((await snapshot("?turns=20&countEarlier=false&before=u30")).body);
      expect(page.turns.map((t) => t.id)).toEqual(
        Array.from({ length: 20 }, (_, i) => `u${i + 10}`),
      );
      expect(page.hasMoreTurns).toBe(true);
      expect(page.earlierTurns).toBe(0);
      expect(prepare.mock.calls.some(([sql]) => /count\(\*\).*from "turns"/i.test(sql))).toBe(
        false,
      );
    } finally {
      prepare.mockRestore();
    }
  });

  it("rejects a query it can't answer", async () => {
    seedSession();
    rootTurn(0);
    expect((await snapshot("?turns=0")).status).toBe(400);
    expect((await snapshot("?before=u0")).status).toBe(400);
    expect((await snapshot("?turns=2&before=u0&item=out-0")).status).toBe(400);
    const empty = parse((await snapshot("?turns=5")).body);
    expect(turnIds(empty)).toEqual(["u0"]);
  });
});

describe("sessionSnapshot with SQLite", () => {
  it("focuses an older item through 17 card-linked child threads without parentItemId", () => {
    const mem = openDatabase(":memory:");
    try {
      const store = new EventStore(mem.db);
      const artifacts = new ArtifactService(mem.db, store, tmpdir());
      const [created, rootThread] = sampleSessionEvent();
      store.append([
        created as NewEvent,
        rootThread as NewEvent,
        a({ type: "turn.started", threadId: "t1", turnId: "u1" }),
      ]);
      let parentThreadId = "t1";
      let parentTurnId = "u1";
      const childIds = Array.from({ length: 17 }, (_, i) => `deep-${i + 1}`);
      for (const id of childIds) {
        const turnId = `${id}-turn`;
        store.append([
          a({ type: "thread.started", thread: { id, parentThreadId, agentType: "reviewer" } }),
          a({
            type: "item.completed",
            threadId: parentThreadId,
            turnId: parentTurnId,
            item: { id: `${id}-card`, kind: "subagent", status: "completed", childThreadId: id },
          }),
          a({ type: "turn.completed", threadId: parentThreadId, turnId: parentTurnId }),
          a({ type: "turn.started", threadId: id, turnId }),
        ]);
        parentThreadId = id;
        parentTurnId = turnId;
      }
      store.append([
        a({
          type: "item.completed",
          threadId: parentThreadId,
          turnId: parentTurnId,
          item: {
            id: "deep-message",
            kind: "assistant_message",
            status: "completed",
            text: "Done",
          },
        }),
        a({ type: "turn.completed", threadId: parentThreadId, turnId: parentTurnId }),
        a({ type: "turn.started", threadId: "t1", turnId: "u2" }),
        a({ type: "turn.completed", threadId: "t1", turnId: "u2" }),
      ]);

      const snap = parse(
        sessionSnapshot({ db: mem.db, store, artifacts }, "s1", {
          turns: 1,
          countEarlier: false,
          item: "deep-message",
        }),
      );
      expect(turnIds(snap)).toEqual(["u2"]);
      expect(snap.focused?.turns.map((turn) => turn.id).sort()).toEqual(
        ["u1", ...childIds.map((id) => `${id}-turn`)].sort(),
      );
      expect(snap.focused?.threads.map((thread) => thread.id).sort()).toEqual(
        ["t1", ...childIds].sort(),
      );
      expect(snap.focused?.items.map((entry) => entry.item.id)).toContain("deep-message");
    } finally {
      mem.close();
    }
  });

  it("executes index seeks without temporary B-tree sorting for paginated snapshot queries", () => {
    using client = openDatabase(":memory:").client;
    const store = new EventStore(drizzle({ client }));
    seedSession(store);
    subagentTurn(1, store);
    for (const n of [0, 2, 3, 4, 5]) rootTurn(n, undefined, store);
    client.exec(`
      UPDATE turns SET started_at = CASE WHEN id IN ('u0', 'u5')
        THEN '2026-11-21T12:00:00.000Z' ELSE '2026-11-21T12:01:00.000Z' END
      WHERE session_id = 's1' AND thread_id = 't1'
    `);
    client.exec("UPDATE threads SET parent_item_id = NULL WHERE session_id = 's1' AND id = 'c1'");
    const logQuery = vi.fn<(sql: string, params: unknown[]) => void>();
    const db = drizzle({ client, logger: { logQuery } });
    const deps = { db, store, artifacts: new ArtifactService(db, store, tmpdir()) };
    const plansFor = (pattern: RegExp) =>
      logQuery.mock.calls
        .filter(([sql]) => pattern.test(sql))
        .map(([sql, params]) =>
          (
            client
              .prepare(`EXPLAIN QUERY PLAN ${sql}`)
              .all(...(params as SQLInputValue[])) as Array<{
              detail: string;
            }>
          )
            .map((row) => row.detail)
            .join("\n"),
        );
    const pageQueries = /from "turns".*order by .*limit /i;
    const countQueries = /count\(\*\).*from "turns"/i;
    const sameTimeRange =
      "turns_thread_started (session_id=? AND thread_id=? AND started_at=? AND rowid<?)";
    const olderRange = "turns_thread_started (session_id=? AND thread_id=? AND started_at<?)";

    sessionSnapshot(deps, "s1", { turns: 2, countEarlier: false, item: "c1-msg" });
    const latest = plansFor(pageQueries);
    expect(latest).toEqual([expect.stringContaining("turns_thread_started")]);
    expect(latest[0]).not.toContain("TEMP B-TREE");
    expect(plansFor(/from "items".*"turn_id" in/i)).toEqual(
      expect.arrayContaining([expect.stringContaining("items_turn")]),
    );
    expect(plansFor(/from "threads".*"parent_item_id" in/i)).toEqual(
      expect.arrayContaining([
        expect.stringContaining("threads_parent_item (session_id=? AND parent_item_id=?)"),
      ]),
    );
    expect(plansFor(/from "items".*json_extract/i)).toEqual([
      expect.stringContaining("items_thread_kind (session_id=? AND thread_id=? AND kind=?)"),
    ]);

    logQuery.mockClear();
    const tiedPage = sessionSnapshot(deps, "s1", { turns: 1, before: "u4", countEarlier: false });
    expect(turnIds(tiedPage)).toEqual(["u3"]);
    expect(tiedPage.hasMoreTurns).toBe(true);
    const tied = plansFor(pageQueries);
    expect(tied).toEqual([expect.stringContaining(sameTimeRange)]);
    expect(tied[0]).not.toContain("TEMP B-TREE");
    expect(plansFor(countQueries)).toEqual([]);

    logQuery.mockClear();
    const mixedPage = sessionSnapshot(deps, "s1", { turns: 2, before: "u2" });
    expect(turnIds(mixedPage)).toEqual(["c1-turn", "u1", "u5"]);
    expect(mixedPage.earlierTurns).toBe(1);
    const mixed = plansFor(pageQueries);
    expect(mixed).toEqual([
      expect.stringContaining(sameTimeRange),
      expect.stringContaining(olderRange),
    ]);
    expect(mixed.join("\n")).not.toContain("TEMP B-TREE");
    expect(plansFor(countQueries)).toEqual([
      expect.stringContaining(`COVERING INDEX ${sameTimeRange}`),
      expect.stringContaining(`COVERING INDEX ${olderRange}`),
    ]);
  });
});
