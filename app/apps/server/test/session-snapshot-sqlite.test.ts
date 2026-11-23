import { tmpdir } from "node:os";
import type { SQLInputValue } from "node:sqlite";
import type { NewEvent } from "@codeden/contracts";
import { drizzle } from "drizzle-orm/node-sqlite";
import { describe, expect, it, vi } from "vitest";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { ArtifactService } from "../src/services/artifacts";
import { sessionSnapshot } from "../src/services/sessions/snapshot";
import { sampleSessionEvent } from "./helpers";
import {
  parse,
  rootTurn,
  seedSession,
  snapshotEvent,
  subagentTurn,
  turnIds,
} from "./support/session-snapshot-fixture";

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
        snapshotEvent({ type: "turn.started", threadId: "t1", turnId: "u1" }),
      ]);
      let parentThreadId = "t1";
      let parentTurnId = "u1";
      const childIds = Array.from({ length: 17 }, (_, i) => `deep-${i + 1}`);
      for (const id of childIds) {
        const turnId = `${id}-turn`;
        store.append([
          snapshotEvent({
            type: "thread.started",
            thread: { id, parentThreadId, agentType: "reviewer" },
          }),
          snapshotEvent({
            type: "item.completed",
            threadId: parentThreadId,
            turnId: parentTurnId,
            item: { id: `${id}-card`, kind: "subagent", status: "completed", childThreadId: id },
          }),
          snapshotEvent({ type: "turn.completed", threadId: parentThreadId, turnId: parentTurnId }),
          snapshotEvent({ type: "turn.started", threadId: id, turnId }),
        ]);
        parentThreadId = id;
        parentTurnId = turnId;
      }
      store.append([
        snapshotEvent({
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
        snapshotEvent({ type: "turn.completed", threadId: parentThreadId, turnId: parentTurnId }),
        snapshotEvent({ type: "turn.started", threadId: "t1", turnId: "u2" }),
        snapshotEvent({ type: "turn.completed", threadId: "t1", turnId: "u2" }),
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
    subagentTurn(store, 1);
    for (const n of [0, 2, 3, 4, 5]) rootTurn(store, n);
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
