import type { ProviderAccount, Snapshot } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotHelpersPanel } from "@/components/bots/bot-helpers-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const PICKED = {
  harness: "alpha",
  model: "model-a",
  accountId: "acct-1",
  role: "Reads the sources",
  effort: "high",
};

const SAVED = { mode: "manual", maxConcurrency: 2, failoverOnLimit: true, subAgents: [PICKED] };

const MODELS = {
  models: [
    { provider: "beta", accountId: "acct-2", model: "model-b", label: "Work · model-b" },
    { provider: "alpha", accountId: "acct-1", model: "model-a", label: "Home · model-a" },
    { provider: "beta", accountId: "host:beta", model: "model-b", label: "Hidden · model-b" },
    { provider: "delta", accountId: "host:delta", model: "model-d", label: "This computer" },
    { provider: "acme", accountId: "host:acme", model: "acme-1", label: "Local model" },
  ],
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

function serveBot(config: unknown, status = "valid", refusal?: string) {
  let bot = { subagentConfig: config, subagentConfigStatus: status };
  const saved: unknown[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    if (String(input).endsWith("/chat-models")) return json(MODELS);
    if (init?.method === "PATCH") {
      const { subagentConfig } = JSON.parse(String(init.body)) as { subagentConfig: unknown };
      saved.push(subagentConfig);
      if (refusal) return json({ error: { code: refusal, message: "raw server text" } }, 403);
      bot = {
        subagentConfig: subagentConfig ?? null,
        subagentConfigStatus: subagentConfig ? "valid" : "missing",
      };
    }
    return json({ bot });
  });
  return saved;
}

async function openPanel(
  enabled: readonly boolean[] = [true, true],
  readOnly = false,
  { extra = [], disabled = [] }: { extra?: readonly object[]; disabled?: string[] } = {},
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const next: Snapshot = {
    ...snapshot,
    settings: {
      ...snapshot.settings,
      providers: { ...snapshot.settings.providers, disabled },
    },
    providers: [
      { id: "alpha", capabilities: { autoFallback: true } },
      { id: "beta", capabilities: { autoFallback: true } },
      { id: "gamma", capabilities: { autoFallback: false } },
    ],
  };
  const account = (id: string, providerKind: string, on: boolean) => ({
    account: {
      id,
      providerKind,
      label: `Label ${id}`,
      enabled: on,
      archivedAt: null,
      authMode: "subscription_cli",
    },
  });
  const list = {
    accounts: [
      account("acct-1", "alpha", enabled[0] ?? false),
      account("acct-2", "beta", enabled[1] ?? false),
      account("acct-3", "gamma", true),
      ...extra.map((account) => ({ account })),
    ] as unknown as { account: ProviderAccount }[],
  };
  const client = {
    ...base,
    getSnapshot: async () => next,
    providerAccounts: { ...base.providerAccounts, list: async () => list },
  } as unknown as typeof base;
  const onSaved = vi.fn();
  renderWithClient(<BotHelpersPanel botId="bot-1" readOnly={readOnly} onSaved={onSaved} />, client);
  const panel = screen.getByTestId("bot-helpers-panel") as HTMLDetailsElement;
  panel.open = true;
  fireEvent(panel, new Event("toggle"));
  return onSaved;
}

const pressed = (testId: string) =>
  within(screen.getByTestId(testId))
    .getAllByRole("button")
    .filter((button) => button.getAttribute("aria-pressed") === "true")
    .map((button) => button.textContent);

const press = (testId: string, name: string) =>
  fireEvent.click(within(screen.getByTestId(testId)).getByRole("button", { name }));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("bot helpers", () => {
  it("keeps every saved value it does not show", async () => {
    const saved = serveBot(SAVED);
    const onSaved = await openPanel();
    await screen.findByTestId("bot-helpers-list");
    expect(pressed("bot-helpers-mode")).toEqual(["Choose"]);
    expect(pressed("bot-helpers-max")).toEqual(["2"]);
    expect(await screen.findByText("Label acct-1 · Reads the sources")).toBeTruthy();

    press("bot-helpers-max", "3");
    await waitFor(() => expect(pressed("bot-helpers-max")).toEqual(["3"]));
    expect(saved).toEqual([{ ...SAVED, maxConcurrency: 3 }]);
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("adds a chosen model and removes it again", async () => {
    const saved = serveBot(SAVED);
    await openPanel();
    const add = await screen.findByTestId("bot-helpers-add");
    fireEvent.keyDown(within(add).getByRole("button"), { key: "ArrowDown" });
    const menu = await screen.findByTestId("bot-model-picker-menu");
    fireEvent.click(await within(menu).findByRole("menuitem", { name: "Work · model-b" }));
    expect(within(menu).queryByText(/Bot default/)).toBeNull();
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({
      ...SAVED,
      subAgents: [PICKED, { harness: "beta", accountId: "acct-2", model: "model-b" }],
    });

    fireEvent.click(await screen.findByRole("button", { name: "Remove helper 1" }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toEqual({
      ...SAVED,
      subAgents: [{ harness: "beta", accountId: "acct-2", model: "model-b" }],
    });
  });

  it("stores this computer's own login without an account the server cannot look up", async () => {
    const saved = serveBot({ ...SAVED, subAgents: [] });
    await openPanel();
    const add = await screen.findByTestId("bot-helpers-add");
    fireEvent.keyDown(within(add).getByRole("button"), { key: "ArrowDown" });
    const own = await screen.findByRole("menuitem", { name: "This computer" });
    expect(screen.queryByRole("menuitem", { name: "Hidden · model-b" })).toBeNull();
    fireEvent.click(own);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({
      ...SAVED,
      subAgents: [{ harness: "delta", accountId: null, model: "model-d" }],
    });
  });

  it("starts switched off and says when automatic splitting cannot work", async () => {
    const saved = serveBot(null, "missing");
    await openPanel([true, false]);
    await screen.findByTestId("bot-helpers-mode");
    expect(pressed("bot-helpers-mode")).toEqual(["Off"]);
    expect(screen.queryByTestId("bot-helpers-max")).toBeNull();

    press("bot-helpers-mode", "Auto");
    const note = await screen.findByTestId("bot-helpers-auto-note");
    expect(note.textContent).toBe(
      "Auto needs at least 2 active accounts in Settings that support automatic splitting. You have 1. Choose works with fewer.",
    );
    expect(saved).toEqual([
      { mode: "auto", maxConcurrency: 2, failoverOnLimit: false, subAgents: [] },
    ]);
  });

  it("says a saved helper whose account is off gets no work", async () => {
    serveBot({ ...SAVED, subAgents: [PICKED, { harness: "beta", accountId: "acct-2" }] });
    await openPanel([true, false]);
    const list = await screen.findByTestId("bot-helpers-list");
    expect(within(list).getAllByText(/off or removed/)).toHaveLength(1);
    press("bot-helpers-mode", "Auto");
    const note = await screen.findByTestId("bot-helpers-auto-note");
    expect(note.textContent).toBe("Work goes to the 1 helpers listed under Choose.");
  });

  it("treats a provider it has never seen like any other", async () => {
    const saved = serveBot({ ...SAVED, subAgents: [] });
    await openPanel();
    const add = await screen.findByTestId("bot-helpers-add");
    fireEvent.keyDown(within(add).getByRole("button"), { key: "ArrowDown" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Local model" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({
      ...SAVED,
      subAgents: [{ harness: "acme", accountId: null, model: "acme-1" }],
    });
    expect(screen.queryByText(/off or removed/)).toBeNull();
  });

  it.each([
    ["an API key", "api_key", "vault:1"],
    ["no login", "local_none", null],
  ])("offers a provider whose only account uses %s", async (_, authMode, vaultSecretRef) => {
    const saved = serveBot({ ...SAVED, subAgents: [] });
    const own = {
      id: "acct-acme",
      providerKind: "acme",
      label: "Studio",
      enabled: true,
      archivedAt: null,
      authMode,
      vaultSecretRef,
    };
    await openPanel([true, true], false, { extra: [own] });
    const add = await screen.findByTestId("bot-helpers-add");
    fireEvent.keyDown(within(add).getByRole("button"), { key: "ArrowDown" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Local model" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({
      ...SAVED,
      subAgents: [{ harness: "acme", accountId: "acct-acme", model: "acme-1" }],
    });
    expect(await screen.findByText("Studio")).toBeTruthy();
  });

  it("says a saved helper whose provider is switched off gets no work", async () => {
    serveBot(SAVED);
    await openPanel([true, true], false, { disabled: ["alpha"] });
    expect(await screen.findByText(/off or removed/)).toBeTruthy();
  });

  it("does not overwrite helpers that were changed somewhere else", async () => {
    const saved = serveBot(SAVED);
    await openPanel();
    await screen.findByTestId("bot-helpers-list");
    const elsewhere = { ...SAVED, maxConcurrency: 1, subAgents: [PICKED, PICKED] };
    const later = serveBot(elsewhere);
    press("bot-helpers-max", "3");
    expect((await screen.findByRole("alert")).textContent).toContain("changed somewhere else");
    expect(pressed("bot-helpers-max")).toEqual(["1"]);
    expect(screen.getByRole("button", { name: "Remove helper 2" })).toBeTruthy();
    press("bot-helpers-max", "3");
    await waitFor(() => expect(later).toEqual([{ ...elsewhere, maxConcurrency: 3 }]));
    expect(saved).toEqual([]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("counts only accounts whose provider can take split work", async () => {
    serveBot({ ...SAVED, mode: "auto", subAgents: [] });
    await openPanel();
    const note = await screen.findByTestId("bot-helpers-auto-note");
    expect(note.textContent).toBe("Work is split across 2 of your registered accounts.");
  });

  it("explains a refusal and keeps the saved choice", async () => {
    serveBot(SAVED, "valid", "subscription_owner_only_required");
    const onSaved = await openPanel();
    await screen.findByTestId("bot-helpers-mode");
    press("bot-helpers-mode", "Auto");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Limit the channel to yourself");
    expect(alert.textContent).not.toContain("raw server text");
    expect(pressed("bot-helpers-mode")).toEqual(["Choose"]);
    expect(onSaved).not.toHaveBeenCalled();
  });

  it("offers only a reset when the saved settings cannot be read", async () => {
    const saved = serveBot(null, "corrupt");
    await openPanel();
    fireEvent.click(await screen.findByRole("button", { name: "Reset" }));
    await screen.findByTestId("bot-helpers-mode");
    expect(saved).toEqual([null]);
    expect(pressed("bot-helpers-mode")).toEqual(["Off"]);
  });

  it("lets a view-only device read but not change", async () => {
    serveBot(SAVED);
    await openPanel([true, true], true);
    await screen.findByTestId("bot-helpers-list");
    expect(screen.queryByTestId("bot-helpers-add")).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove helper 1" })).toBeNull();
    for (const button of within(screen.getByTestId("bot-helpers-mode")).getAllByRole("button"))
      expect((button as HTMLButtonElement).disabled).toBe(true);
  });
});
