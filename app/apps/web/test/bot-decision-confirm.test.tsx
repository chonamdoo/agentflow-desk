import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotDashboardPanel } from "@/components/bots/bot-dashboard-panel";
import { renderWithClient } from "./utils";

interface Item {
  itemId: string;
  title: string;
  reason: string;
  status: "open" | "resolved" | "dismissed";
  evidenceLinks: unknown[];
  updatedAt: number;
}

const evidence = { kind: "bot_run", targetId: "run-1", label: "Run 1", verified: true };

function item(patch: Partial<Item> = {}): Item {
  return {
    itemId: "dec-1",
    title: "Ship canary first",
    reason: "Lower risk",
    status: "open",
    evidenceLinks: [evidence],
    updatedAt: 1,
    ...patch,
  };
}

function serve(initial: Item[]) {
  const store = { items: initial, sent: [] as Array<{ decisionItems: Partial<Item>[] }> };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as { decisionItems: Partial<Item>[] };
        store.sent.push(body);
        store.items = body.decisionItems.map((d) => item({ evidenceLinks: [], reason: "", ...d }));
        return Response.json({ botId: "bot-1", decisionItems: store.items });
      }
      return Response.json({
        botId: "bot-1",
        state: "empty",
        starterQuestions: [],
        confirmedVersion: 0,
        codingComplete: false,
        goal: "",
        milestones: [],
        preview: null,
        confirmed: null,
        metrics: [],
        decisionItems: store.items,
        pendingApprovalsCount: 0,
        staleAfterSec: 3600,
        freshness: "unknown",
        stale: false,
        completionTruth: "bot_milestone",
      });
    }),
  );
  return store;
}

afterEach(() => vi.unstubAllGlobals());

describe("confirming bot dashboard decisions", () => {
  it("confirms only the chosen decision", async () => {
    const store = serve([item(), item({ itemId: "dec-2", title: "Rename the app" })]);
    renderWithClient(<BotDashboardPanel botId="bot-1" />);
    await userEvent.click(await screen.findByRole("button", { name: "Confirm Rename the app" }));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-decision-dec-2").textContent).toContain("Confirmed"),
    );
    expect(store.items.map((d) => d.status)).toEqual(["open", "resolved"]);
    expect(store.sent[0]?.decisionItems[0]?.evidenceLinks).toEqual([evidence]);
    expect(screen.queryByTestId("bot-dashboard-decision-resolve-dec-2")).toBeNull();
    expect(screen.getByTestId("bot-dashboard-decision-resolve-dec-1")).toBeTruthy();
  });

  it("says so when the decision is gone, and sends nothing", async () => {
    const store = serve([item()]);
    renderWithClient(<BotDashboardPanel botId="bot-1" />);
    const button = await screen.findByTestId("bot-dashboard-decision-resolve-dec-1");
    store.items = [];
    await userEvent.click(button);
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain("no longer there"),
    );
    expect(store.sent).toHaveLength(0);
    await waitFor(() => expect(screen.queryByTestId("bot-dashboard-decision-dec-1")).toBeNull());
  });

  it("shows words instead of a button when read-only", async () => {
    serve([item(), item({ itemId: "dec-2", status: "dismissed" })]);
    renderWithClient(<BotDashboardPanel botId="bot-1" readOnly />);
    expect((await screen.findByTestId("bot-dashboard-decision-dec-1")).textContent).toContain(
      "Undecided",
    );
    expect(screen.getByTestId("bot-dashboard-decision-dec-2").textContent).toContain("Dismissed");
    expect(screen.queryByTestId("bot-dashboard-decision-resolve-dec-1")).toBeNull();
  });
});
