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
});
