import type { ProviderAccountWithStatus, Snapshot } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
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

const SERVER_HARNESSES = new Set(["alpha", "beta", "gamma", "delta", "acme", "cursor"]);

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

function serveBot(config: unknown, status = "valid", refusal?: string, models: object = MODELS) {
  let bot = { subagentConfig: config, subagentConfigStatus: status };
  const saved: unknown[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    if (String(input).endsWith("/chat-models")) return json(models);
    if (init?.method === "PATCH") {
      const { subagentConfig } = JSON.parse(String(init.body)) as {
        subagentConfig: { subAgents?: { harness: string }[] } | null;
      };
      saved.push(subagentConfig);
      if (refusal) return json({ error: { code: refusal, message: "raw server text" } }, 403);
      if (subagentConfig?.subAgents?.some(({ harness }) => !SERVER_HARNESSES.has(harness)))
        return json({ error: { code: "invalid_subagent_config", message: "unsupported" } }, 400);
      bot = {
        subagentConfig: subagentConfig ?? null,
        subagentConfigStatus: subagentConfig ? "valid" : "missing",
      };
    }
    return json({ bot });
  });
  return saved;
}

function descriptor(id: string, autoFallback: boolean) {
  return {
    id,
    displayName: id,
    aliases: [],
    enabled: true,
    setupLabel: id,
    setupSubtitle: "",
    loginCommand: null,
    loginDeferredToSession: false,
    manualRefreshOnly: false,
    modelRefresh: "background",
    capabilities: {
      reasoningEffort: false,
      routingTools: false,
      autoFallback,
      afCodingDelegation: false,
      readOnly: true,
      liveTodoStream: false,
      liveSubagentStream: false,
    },
    cliSyncSupported: false,
    cliSyncPath: null,
    configRoot: null,
  };
}

async function openPanel(
  enabled: readonly boolean[] = [true, true],
  readOnly = false,
  {
    extra = [],
    disabled = [],
    providers,
    candidates,
    getSnapshot,
    onQueryClient,
  }: {
    extra?: readonly { id: string; authState?: string; failureClass?: string }[];
    disabled?: string[];
    providers?: Snapshot["providers"];
    candidates?: () => Promise<{ provider: string; model: string; account: string }[]>;
    getSnapshot?: () => Promise<Snapshot>;
    onQueryClient?: (qc: QueryClient) => void;
  } = {},
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const next: Snapshot = {
    ...snapshot,
    settings: {
      ...snapshot.settings,
      providers: { ...snapshot.settings.providers, disabled },
    },
    providers: providers ?? [
      descriptor("alpha", true),
      descriptor("beta", true),
      descriptor("gamma", false),
      descriptor("delta", false),
      descriptor("acme", false),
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
    status: { authState: "ready" },
  });
  const list = {
    accounts: [
      account("acct-1", "alpha", enabled[0] ?? false),
      account("acct-2", "beta", enabled[1] ?? false),
      account("acct-3", "gamma", true),
      ...extra.map(({ authState = "ready", failureClass, ...account }) => ({
        account,
        status: { authState, failureClass },
      })),
    ] as unknown as ProviderAccountWithStatus[],
  };
  const client = {
    ...base,
    getSnapshot: getSnapshot ?? (async () => next),
    providerAccounts: { ...base.providerAccounts, list: async () => list },
    sessionPolicy: {
      candidates:
        candidates ??
        (async () => [
          ...list.accounts.flatMap(({ account }) =>
            ["acme-1", account.defaultModel ?? "other"].map((model) => ({
              provider: account.providerKind,
              model,
              account: account.id,
            })),
          ),
          ...MODELS.models.map(({ provider, accountId, model }) => ({
            provider,
            model,
            account: accountId.startsWith("host:") ? "default" : accountId,
          })),
        ]),
    },
  } as unknown as typeof base;
  const onSaved = vi.fn();
  const { queryClient } = renderWithClient(
    <BotHelpersPanel botId="bot-1" readOnly={readOnly} onSaved={onSaved} />,
    client,
  );
  onQueryClient?.(queryClient);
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
    expect(within(menu).queryByText(/Bot default|봇 기본값/)).toBeNull();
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

  it("does not count an account whose payment stopped", async () => {
    const unpaid = {
      id: "acct-4",
      providerKind: "alpha",
      label: "Unpaid",
      enabled: true,
      archivedAt: null,
      authMode: "subscription_cli",
      failureClass: "billing_inactive",
    };
    serveBot({ ...SAVED, subAgents: [{ harness: "alpha", accountId: "acct-4" }] });
    await openPanel([true, false], false, { extra: [unpaid] });
    const list = await screen.findByTestId("bot-helpers-list");
    expect(within(list).getByText(/Payment stopped/)).toBeTruthy();
    expect(within(list).queryByText(/off or removed/)).toBeNull();
    press("bot-helpers-mode", "Auto");
    const note = await screen.findByTestId("bot-helpers-auto-note");
    expect(note.textContent).toContain("You have 1.");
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

  const keyed = (id: string, over: object = {}) => ({
    id,
    providerKind: "acme",
    label: `Studio ${id}`,
    enabled: true,
    archivedAt: null,
    authMode: "api_key",
    vaultSecretRef: `vault:${id}`,
    defaultModel: null,
    ...over,
  });
  const NO_MODELS = { models: [] };
  const optionNames = async (testId = "bot-helpers-add") => {
    const row = await screen.findByTestId(testId);
    fireEvent.keyDown(within(row).getAllByRole("button")[0] as HTMLElement, { key: "ArrowDown" });
    const menu = await screen.findByTestId("bot-model-picker-menu");
    await waitFor(() =>
      expect(
        within(menu).queryByText(/Loading models\.\.\.|모델 목록 불러오는 중\.\.\./),
      ).toBeNull(),
    );
    return within(menu)
      .queryAllByRole("menuitem")
      .map((item) => item.textContent);
  };

  it("locks helper pickers and offers no accounts while the server's provider list is empty", async () => {
    serveBot({
      ...SAVED,
      subAgents: [
        { harness: "unrunnable", accountId: "u1" },
        { harness: "claude", accountId: "removed" },
      ],
    });
    await openPanel([true, true], false, {
      extra: [
        keyed("u1", { providerKind: "unrunnable", defaultModel: "u-1" }),
        keyed("one", { providerKind: "ollama", authMode: "local_none", defaultModel: "o-1" }),
      ],
      providers: [],
      candidates: async () => [grant("one", "o-1", "ollama"), grant("acct-2", "model-b", "beta")],
    });
    const list = await screen.findByTestId("bot-helpers-list");
    expect(within(list).queryByText(/cannot check this provider|off or removed/)).toBeNull();
    expect(within(list).getByRole("status").textContent).toContain("Loading providers");
    const addPicker = within(screen.getByTestId("bot-helpers-add")).getByRole(
      "button",
    ) as HTMLButtonElement;
    expect(addPicker.disabled).toBe(true);
  });

  it("does not offer a provider the server cannot run, and says it cannot check the saved helper", async () => {
    serveBot({ ...SAVED, subAgents: [{ harness: "unrunnable", accountId: "u1" }] });
    await openPanel([true, true], false, {
      extra: [keyed("u1", { providerKind: "unrunnable", defaultModel: "u-1" })],
    });
    const list = await screen.findByTestId("bot-helpers-list");
    expect(within(list).getAllByText(/cannot check this provider/)).toHaveLength(1);
    expect(within(list).queryByText(/off or removed/)).toBeNull();
    expect((await optionNames()).filter((name) => name?.startsWith("Studio"))).toEqual([]);
  });

  it.each([
    ["an API key", "api_key"],
    ["no login", "local_none"],
  ])(
    "offers an account with %s even when the server lists no models for it",
    async (_, authMode) => {
      const saved = serveBot({ ...SAVED, subAgents: [] }, "valid", undefined, NO_MODELS);
      await openPanel([true, true], false, {
        extra: [keyed("one", { authMode }), keyed("two", { authMode, defaultModel: "acme-2" })],
      });
      expect(await optionNames()).toEqual([
        "Studio one · Account default model",
        "Studio two · acme-2",
      ]);
      fireEvent.click(screen.getByRole("menuitem", { name: "Studio one · Account default model" }));
      await waitFor(() => expect(saved).toHaveLength(1));
      expect(saved[0]).toEqual({
        ...SAVED,
        subAgents: [{ harness: "acme", accountId: "one", model: null }],
      });
      expect(await screen.findByText("Studio one")).toBeTruthy();
      expect(screen.queryByText(/off or removed/)).toBeNull();
    },
  );

  it("keeps two accounts of one provider apart when only the model changes", async () => {
    const saved = serveBot({
      ...SAVED,
      subAgents: [{ harness: "acme", accountId: "two", model: "acme-0" }],
    });
    await openPanel([true, true], false, { extra: [keyed("one"), keyed("two")] });
    const names = await optionNames("bot-helpers-list");
    expect(names).toContain("Studio one · acme-1");
    expect(names).not.toContain("Local model");
    fireEvent.click(screen.getByRole("menuitem", { name: "Studio two · acme-1" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({
      ...SAVED,
      subAgents: [{ harness: "acme", accountId: "two", model: "acme-1", effort: null }],
    });
  });

  const grant = (account: string, model: string, provider = "acme") => ({
    provider,
    model,
    account,
  });

  it("offers an account only for the models allowed to it", async () => {
    const saved = serveBot({
      ...SAVED,
      subAgents: [{ harness: "acme", accountId: "three", model: "acme-1" }],
    });
    await openPanel([true, true], false, {
      extra: [keyed("one"), keyed("two"), keyed("three")],
      candidates: async () => [
        grant("one", "acme-1"),
        grant("two", "acme-9"),
        grant("acct-2", "model-b", "beta"),
      ],
    });
    const names = await optionNames();
    expect(names.filter((name) => name?.startsWith("Studio"))).toEqual(["Studio one · acme-1"]);
    expect(names).toContain("Work · model-b");
    expect(screen.getByText("Studio three")).toBeTruthy();
    expect(screen.queryByText(/off or removed|cannot check this provider/)).toBeNull();
    expect(saved).toEqual([]);
  });

  it("offers a signed-in model only when it is allowed for that login", async () => {
    serveBot({ ...SAVED, subAgents: [] });
    await openPanel([true, true], false, {
      candidates: async () => [
        grant("acct-2", "model-b", "beta"),
        grant("acct-1", "model-b", "alpha"),
        grant("acct-1", "model-d", "delta"),
        grant("default", "acme-1"),
      ],
    });
    expect(await optionNames()).toEqual(["Work · model-b", "Local model"]);
  });

  it("offers the account default only when some model is allowed to the account", async () => {
    serveBot({ ...SAVED, subAgents: [] }, "valid", undefined, NO_MODELS);
    await openPanel([true, true], false, {
      extra: [keyed("one"), keyed("two")],
      candidates: async () => [grant("one", "anything")],
    });
    expect(await optionNames()).toEqual(["Studio one · Account default model"]);
  });

  it("reads an allowed entry written with another name of the provider", async () => {
    serveBot({ ...SAVED, subAgents: [] }, "valid", undefined, NO_MODELS);
    await openPanel([true, true], false, {
      extra: [keyed("one", { defaultModel: "acme-2" })],
      providers: [{ ...descriptor("acme", false), aliases: ["acme-cli"] }],
      candidates: async () => [grant("one", "acme-2", "acme-cli")],
    });
    expect(await optionNames()).toEqual(["Studio one · acme-2"]);
  });

  it("shows an error and retries when loading the provider snapshot fails", async () => {
    serveBot({ ...SAVED, subAgents: [] });
    const base = createMockClient();
    const snap = await base.getSnapshot();
    const next: Snapshot = {
      ...snap,
      providers: [descriptor("alpha", true), descriptor("beta", true)],
    };
    let calls = 0;
    await openPanel([true, true], false, {
      getSnapshot: async () => {
        calls += 1;
        if (calls === 1) throw new Error("snapshot down");
        return next;
      },
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Could not load the provider list.");
    fireEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    await screen.findByTestId("bot-helpers-list");
    expect(calls).toBeGreaterThanOrEqual(2);
  });

  it("keeps showing helpers when a background snapshot refetch fails after data loaded", async () => {
    serveBot({ ...SAVED, subAgents: [] });
    const base = createMockClient();
    const snap = await base.getSnapshot();
    const next: Snapshot = {
      ...snap,
      providers: [descriptor("alpha", true), descriptor("beta", true)],
    };
    let calls = 0;
    let qc: QueryClient | undefined;
    await openPanel([true, true], false, {
      getSnapshot: async () => {
        calls += 1;
        if (calls >= 2) throw new Error("background refresh failed");
        return next;
      },
      onQueryClient: (client) => {
        qc = client;
      },
    });
    await screen.findByTestId("bot-helpers-list");
    await qc?.refetchQueries({ queryKey: ["snapshot"] });
    await waitFor(() => expect(calls).toBeGreaterThanOrEqual(2));
    expect(screen.getByTestId("bot-helpers-list")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("leaves out listed models of a provider that cannot run or is switched off", async () => {
    serveBot({ ...SAVED, subAgents: [] }, "valid", undefined, {
      models: [
        { provider: "unrunnable", accountId: "host:unrunnable", model: "u-1", label: "Cannot run" },
        { provider: "alpha", accountId: "acct-1", model: "model-a", label: "Home · model-a" },
        { provider: "beta", accountId: "acct-2", model: "model-b", label: "Work · model-b" },
      ],
    });
    await openPanel([true, true], false, {
      disabled: ["alpha"],
      candidates: async () => [
        grant("default", "u-1", "unrunnable"),
        grant("acct-1", "model-a", "alpha"),
        grant("acct-2", "model-b", "beta"),
      ],
    });
    expect(await optionNames()).toEqual(["Work · model-b"]);
  });

  const writesOnly = (id: string, autoFallback: boolean) => ({
    ...descriptor(id, autoFallback),
    capabilities: { ...descriptor(id, autoFallback).capabilities, readOnly: false },
  });
  const NO_READ_ONLY = "This provider can't enforce read-only.";

  it("shows a model of a provider that cannot run read-only as one that cannot be picked", async () => {
    const saved = serveBot({ ...SAVED, subAgents: [] });
    await openPanel([true, true], false, {
      extra: [keyed("one", { providerKind: "beta", defaultModel: "b-2" })],
      providers: [descriptor("alpha", false), writesOnly("beta", false)],
    });
    await optionNames();
    const items = within(screen.getByTestId("bot-model-picker-menu")).getAllByRole("menuitem");
    expect(items.map((item) => [item.textContent, item.getAttribute("aria-disabled")])).toEqual([
      [`Work · model-b${NO_READ_ONLY}`, "true"],
      ["Home · model-a", null],
      [`Studio one · b-2${NO_READ_ONLY}`, "true"],
    ]);
    fireEvent.click(items[0] as HTMLElement);
    fireEvent.click(items[2] as HTMLElement);
    fireEvent.click(items[1] as HTMLElement);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toMatchObject({ subAgents: [{ harness: "alpha", model: "model-a" }] });
  });

  it("asks to pick again for a saved helper that cannot run read-only, and keeps it as saved", async () => {
    const blocked = { harness: "beta", accountId: "acct-2", model: "model-b" };
    const saved = serveBot({ ...SAVED, maxConcurrency: 1, subAgents: [PICKED, blocked] });
    await openPanel([true, true], false, {
      providers: [descriptor("alpha", true), writesOnly("beta", true)],
    });
    const list = await screen.findByTestId("bot-helpers-list");
    expect(
      within(list).getByText(`Label acct-2 · ${NO_READ_ONLY} Pick another model.`),
    ).toBeTruthy();
    expect(within(list).getAllByText(/Pick another model/)).toHaveLength(1);
    expect(saved).toEqual([]);

    press("bot-helpers-max", "3");
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toMatchObject({ maxConcurrency: 3, subAgents: [PICKED, blocked] });
    press("bot-helpers-mode", "Auto");
    const note = await screen.findByTestId("bot-helpers-auto-note");
    expect(note.textContent).toBe("Work goes to the 1 helpers listed under Choose.");
  });

  it("does not count an account that cannot run read-only for automatic splitting", async () => {
    serveBot(null, "missing");
    await openPanel([true, true], false, {
      providers: [descriptor("alpha", true), writesOnly("beta", true)],
    });
    await screen.findByTestId("bot-helpers-mode");
    press("bot-helpers-mode", "Auto");
    const note = await screen.findByTestId("bot-helpers-auto-note");
    expect(note.textContent).toContain("You have 1.");
  });

  it("asks again instead of guessing when the allowed models cannot be read", async () => {
    serveBot(SAVED);
    let calls = 0;
    await openPanel([true, true], false, {
      candidates: async () => {
        calls += 1;
        if (calls === 1) throw new Error("raw server text");
        return [];
      },
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Could not load");
    expect(alert.textContent).not.toContain("raw server text");
    expect(screen.queryByTestId("bot-helpers-list")).toBeNull();
    fireEvent.click(within(alert).getByRole("button"));
    expect(await screen.findByTestId("bot-helpers-list")).toBeTruthy();
  });

  it.each([
    ["whose key is gone", { authState: "missing_key" }, /off or removed/],
    ["that is off", { enabled: false }, /off or removed/],
    [
      "that only answers through a direct API",
      { providerKind: "openai-responses" },
      /cannot check this provider/,
    ],
    ["of a retired provider", { providerKind: "gemini" }, /cannot check this provider/],
    ["of a local server", { providerKind: "ollama" }, /cannot check this provider/],
    ["of another local server", { providerKind: "lmstudio" }, /cannot check this provider/],
  ])("does not offer an account %s", async (_, over, note) => {
    const account = keyed("one", over);
    serveBot(
      { ...SAVED, subAgents: [{ harness: account.providerKind, accountId: "one", model: "m" }] },
      "valid",
      undefined,
      NO_MODELS,
    );
    await openPanel([true, true], false, { extra: [account] });
    expect(await screen.findByText(note)).toBeTruthy();
    expect(await optionNames()).toEqual([]);
  });

  it("says a saved helper whose provider is switched off gets no work", async () => {
    serveBot(SAVED);
    await openPanel([true, true], false, { disabled: ["alpha"] });
    expect(await screen.findByText(/off or removed/)).toBeTruthy();
  });

  it("keeps a saved helper it cannot check when another setting is saved", async () => {
    const unlisted = { harness: "cursor", accountId: null, model: "composer", effort: null };
    const saved = serveBot({ ...SAVED, maxConcurrency: 1, subAgents: [unlisted] });
    await openPanel();
    expect(await screen.findByText(/cannot check this provider/)).toBeTruthy();
    expect(screen.queryByText(/off or removed/)).toBeNull();
    press("bot-helpers-max", "3");
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toMatchObject({ maxConcurrency: 3, subAgents: [unlisted] });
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
