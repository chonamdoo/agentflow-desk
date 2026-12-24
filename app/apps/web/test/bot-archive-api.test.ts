import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type BotApiSummaryRow,
  fetchBotScopedData,
  fetchBotsInitialHydration,
  filterActiveApiBots,
  isArchivedBotState,
  mapApiBotsToRosterItems,
  mapApiBotToRosterItem,
  mapBotStateToStatus,
  mergeBotDetailIntoRosterItem,
} from "@/components/bots/bots-api";

function makeBotRow(overrides: Partial<BotApiSummaryRow> = {}): BotApiSummaryRow {
  return {
    botId: "bot-alpha",
    slug: "bot-alpha",
    displayName: "Alpha Bot",
    kind: "specialist",
    role: "Ops Assistant",
    soulSha256: "a".repeat(64),
    autonomyLevel: 1,
    execTier: 1,
    policyEpoch: 1,
    state: "active",
    ...overrides,
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("bots-api archived bot handling", () => {
  it("does not map archived state into paused", () => {
    expect(mapBotStateToStatus("paused")).toBe("paused");
    expect(mapBotStateToStatus("estopped")).toBe("paused");
    expect(mapBotStateToStatus("active")).toBe("idle");
    expect(mapBotStateToStatus("archived")).not.toBe("paused");
    expect(mapApiBotToRosterItem(makeBotRow({ state: "archived" })).status).not.toBe("paused");
  });

  it("identifies and filters archived bots from roster collections", () => {
    expect(isArchivedBotState("archived")).toBe(true);
    expect(isArchivedBotState("ARCHIVED")).toBe(true);
    expect(isArchivedBotState(" active ")).toBe(false);
    expect(isArchivedBotState("paused")).toBe(false);

    const rows = [
      makeBotRow({ botId: "bot-active", state: "active" }),
      makeBotRow({ botId: "bot-paused", state: "paused" }),
      makeBotRow({ botId: "bot-archived", state: "archived" }),
    ];
    expect(filterActiveApiBots(rows).map((row) => row.botId)).toEqual(["bot-active", "bot-paused"]);

    const roster = mapApiBotsToRosterItems(rows);
    expect(roster.map((item) => [item.botId, item.status])).toEqual([
      ["bot-active", "idle"],
      ["bot-paused", "paused"],
    ]);
  });

  it("drops archived bots during initial hydration and scoped detail fetches", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const pathname = new URL(url, "http://127.0.0.1").pathname;
      if (pathname === "/api/bots/status") {
        return jsonResponse({ estop: false, runDriverRunning: true, classBEnabled: false });
      }
      if (pathname === "/api/bots") {
        return jsonResponse({
          bots: [
            makeBotRow({ botId: "bot-live", state: "active" }),
            makeBotRow({ botId: "bot-gone", state: "archived" }),
          ],
        });
      }
      if (pathname === "/api/bots/bot-gone") {
        return jsonResponse({
          bot: makeBotRow({ botId: "bot-gone", state: "archived" }),
        });
      }
      if (pathname === "/api/bots/bot-live") {
        return jsonResponse({
          bot: makeBotRow({ botId: "bot-live", state: "paused" }),
        });
      }
      return jsonResponse({});
    });

    const hydrated = await fetchBotsInitialHydration();
    expect(hydrated.bots?.map((row) => row.botId)).toEqual(["bot-live"]);

    const archivedScoped = await fetchBotScopedData("bot-gone");
    expect(archivedScoped.detail).toBeNull();

    const liveScoped = await fetchBotScopedData("bot-live");
    expect(liveScoped.detail?.bot.botId).toBe("bot-live");
  });

  it("wires canonical GET /api/bots/:id/memory notes into scoped bot detail without modifying GET detail", async () => {
    const requestedPaths: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const pathname = new URL(url, "http://127.0.0.1").pathname;
      requestedPaths.push(pathname);
      if (pathname === "/api/bots/bot-mem") {
        return jsonResponse({
          bot: makeBotRow({ botId: "bot-mem", state: "active" }),
        });
      }
      if (pathname === "/api/bots/bot-mem/memory") {
        return jsonResponse({
          botId: "bot-mem",
          notes: [
            {
              noteId: "qax-normal-note",
              title: "Normal Note",
              provenance: "owner",
              status: "active",
              expiresAt: null,
            },
            {
              noteId: "bot-proposed-note",
              title: "Proposed Note",
              provenance: "proposed",
              status: "pending",
              expiresAt: 1790000000000,
            },
          ],
        });
      }
      if (pathname === "/api/bots/bot-items") {
        return jsonResponse({
          bot: makeBotRow({ botId: "bot-items", state: "active" }),
        });
      }
      if (pathname === "/api/bots/bot-items/memory") {
        return jsonResponse({
          botId: "bot-items",
          items: [
            {
              noteId: "item-only-note",
              title: "Items Fallback Note",
              provenance: "verified",
              status: "active",
            },
          ],
        });
      }
      return jsonResponse({});
    });

    const scoped = await fetchBotScopedData("bot-mem");
    expect(requestedPaths).toContain("/api/bots/bot-mem/memory");
    expect(scoped.detail?.memoryNotes).toEqual([
      {
        noteId: "qax-normal-note",
        title: "Normal Note",
        provenance: "owner",
        status: "active",
        expiresAt: null,
      },
      {
        noteId: "bot-proposed-note",
        title: "Proposed Note",
        provenance: "bot_proposed",
        status: "pending",
        expiresAt: 1790000000000,
      },
    ]);

    const merged = mergeBotDetailIntoRosterItem(
      mapApiBotToRosterItem(makeBotRow({ botId: "bot-mem" })),
      scoped.detail!,
    );
    expect(merged.memoryNotes).toEqual([
      {
        noteId: "qax-normal-note",
        title: "Normal Note",
        provenance: "owner",
        status: "active",
      },
      {
        noteId: "bot-proposed-note",
        title: "Proposed Note",
        provenance: "bot_proposed",
        status: "pending",
        expiresAt: new Date(1790000000000).toISOString(),
      },
    ]);

    const itemsScoped = await fetchBotScopedData("bot-items");
    expect(itemsScoped.detail?.memoryNotes).toEqual([
      {
        noteId: "item-only-note",
        title: "Items Fallback Note",
        provenance: "verified",
        status: "active",
      },
    ]);
  });

  it("preserves verified provenance and never maps unknown or expired memory statuses to active", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const path = new URL(url, "http://127.0.0.1").pathname;
      if (path === "/api/bots/bot-status") {
        return jsonResponse({
          bot: makeBotRow({ botId: "bot-status" }),
        });
      }
      if (path === "/api/bots/bot-status/library") return jsonResponse({ entries: [] });
      if (path === "/api/bots/bot-status/memory") {
        return jsonResponse({
          notes: [
            {
              noteId: "n-verified",
              title: "Owner Approved",
              provenance: "verified",
              status: "active",
              expiresAt: Date.now() + 3_600_000,
            },
            {
              noteId: "n-expired-active",
              title: "Past Expiry Active",
              provenance: "verified",
              status: "active",
              expiresAt: 1_700_000_000_000,
            },
            {
              noteId: "n-pending",
              title: "Pending Proposal",
              provenance: "bot_proposed",
              status: "pending",
            },
            {
              noteId: "n-quarantined",
              title: "Quarantined Proposal",
              provenance: "bot_proposed",
              status: "quarantined",
            },
            {
              noteId: "n-unknown",
              title: "Unknown State",
              provenance: "external_feed",
              status: "mystery_state",
            },
            {
              noteId: "n-null-fields",
              title: "Missing Fields",
              provenance: null,
              status: undefined,
            },
          ],
        });
      }
      return jsonResponse({});
    });

    const scoped = await fetchBotScopedData("bot-status");
    expect(scoped.detail).not.toBeNull();
    if (!scoped.detail) {
      throw new Error("Expected scoped.detail");
    }
    const merged = mergeBotDetailIntoRosterItem(
      mapApiBotToRosterItem(makeBotRow({ botId: "bot-status" })),
      scoped.detail,
    );
    expect(
      merged.memoryNotes.map((note) => ({
        noteId: note.noteId,
        provenance: note.provenance,
        status: note.status,
      })),
    ).toEqual([
      { noteId: "n-verified", provenance: "verified", status: "active" },
      { noteId: "n-expired-active", provenance: "verified", status: "expired" },
      { noteId: "n-pending", provenance: "bot_proposed", status: "pending" },
      { noteId: "n-quarantined", provenance: "bot_proposed", status: "quarantined" },
      { noteId: "n-unknown", provenance: "external", status: "unknown" },
      { noteId: "n-null-fields", provenance: "external", status: "unknown" },
    ]);
  });
});
