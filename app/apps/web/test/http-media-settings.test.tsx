import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotRoutingPanel } from "@/components/bots/bot-routing-panel";
import { SecretField } from "@/components/settings/secret-field";
import { ProviderSettings } from "@/components/settings/sections-core";
import { ApiRequestError, type BotRouteStepRecord } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function BotRoutingSwitcher() {
  const [currentBotId, setCurrentBotId] = useState("bot-a");
  return (
    <>
      <button type="button" onClick={() => setCurrentBotId("bot-b")}>
        switch-bot-b
      </button>
      <button type="button" onClick={() => setCurrentBotId("bot-c")}>
        switch-bot-c
      </button>
      <BotRoutingPanel botId={currentBotId} />
    </>
  );
}

beforeEach(() => {
  localStorage.clear();
  act(() => useLocaleStore.getState().setLanguage("en"));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("HTTP Endpoint Allowed Hosts settings", () => {
  it("disables Remove and Add buttons while a host delete PATCH is in flight so a second delete cannot fire on stale state", async () => {
    const client = createMockClient();
    await client.updateSettings({
      providers: { httpEndpointHosts: ["a.venice.ai", "b.venice.ai"] },
    });

    const originalUpdateSettings = client.updateSettings.bind(client);
    let releaseFirstPatch: (() => void) | null = null;
    let firstPatchBlocked = true;
    const updateSpy = vi.spyOn(client, "updateSettings").mockImplementation((patch) => {
      if (firstPatchBlocked) {
        firstPatchBlocked = false;
        return new Promise((resolve, reject) => {
          releaseFirstPatch = () => {
            void originalUpdateSettings(patch).then(resolve, reject);
          };
        });
      }
      return originalUpdateSettings(patch);
    });

    renderWithClient(<ProviderSettings />, client, { withRouter: true });

    const section = await screen.findByTestId("http-endpoint-hosts-section");
    const chipA = await within(section).findByTestId("http-endpoint-host-a.venice.ai");
    const chipB = await within(section).findByTestId("http-endpoint-host-b.venice.ai");
    const removeA = within(chipA).getByRole("button", {
      name: "Remove a.venice.ai",
    }) as HTMLButtonElement;
    const removeB = within(chipB).getByRole("button", {
      name: "Remove b.venice.ai",
    }) as HTMLButtonElement;
    const addBtn = within(section).getByTestId("http-endpoint-host-add") as HTMLButtonElement;

    fireEvent.click(removeA);

    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith({
        providers: { httpEndpointHosts: ["b.venice.ai"] },
      }),
    );
    await waitFor(() => {
      expect(removeA.disabled).toBe(true);
      expect(removeB.disabled).toBe(true);
      expect(addBtn.disabled).toBe(true);
    });

    fireEvent.click(removeB);
    expect(updateSpy).toHaveBeenCalledTimes(1);

    act(() => {
      releaseFirstPatch?.();
    });

    await waitFor(() =>
      expect(within(section).queryByTestId("http-endpoint-host-a.venice.ai")).toBeNull(),
    );
    await waitFor(() => {
      expect(removeB.disabled).toBe(false);
      expect(addBtn.disabled).toBe(false);
    });

    fireEvent.click(removeB);
    await waitFor(() =>
      expect(updateSpy).toHaveBeenLastCalledWith({
        providers: { httpEndpointHosts: [] },
      }),
    );
    await waitFor(() =>
      expect(within(section).queryByTestId("http-endpoint-host-b.venice.ai")).toBeNull(),
    );
  });

  it("clears the previous inline error when a host removal retry succeeds", async () => {
    const client = createMockClient();
    await client.updateSettings({
      providers: { httpEndpointHosts: ["a.venice.ai"] },
    });
    const originalUpdateSettings = client.updateSettings.bind(client);
    let attempts = 0;
    vi.spyOn(client, "updateSettings").mockImplementation(async (patch) => {
      attempts += 1;
      if (attempts === 1) throw new Error("Save failed once");
      return originalUpdateSettings(patch);
    });

    renderWithClient(<ProviderSettings />, client, { withRouter: true });

    const section = await screen.findByTestId("http-endpoint-hosts-section");
    const chipA = await within(section).findByTestId("http-endpoint-host-a.venice.ai");
    const input = within(section).getByTestId("http-endpoint-host-input");
    const removeA = within(chipA).getByRole("button", { name: "Remove a.venice.ai" });

    fireEvent.click(removeA);
    await waitFor(() => {
      expect(within(section).getByRole("alert").textContent).toContain("Save failed once");
      expect(input.getAttribute("aria-invalid")).toBe("true");
    });

    fireEvent.click(removeA);
    await waitFor(() => {
      expect(within(section).queryByTestId("http-endpoint-host-a.venice.ai")).toBeNull();
      expect(within(section).queryByRole("alert")).toBeNull();
      expect(input.getAttribute("aria-invalid")).toBeNull();
    });
  });
});

describe("Dynamic Provider API Keys settings & SecretField", () => {
  it("saves and clears provider.<slug>.apiKey without ever rendering the secret value", async () => {
    const client = createMockClient();
    const setSpy = vi.spyOn(client.secrets, "set");
    const removeSpy = vi.spyOn(client.secrets, "remove");
    const secretVal = "sk-venice-never-render-this-secret-987654";

    const { queryClient } = renderWithClient(<ProviderSettings />, client, { withRouter: true });

    const section = await screen.findByTestId("provider-secret-keys-section");
    const slugInput = within(section).getByTestId("provider-secret-slug-input");
    const valueInput = within(section).getByTestId("provider-secret-value-input");
    const saveBtn = within(section).getByTestId("provider-secret-save-btn");

    fireEvent.change(slugInput, { target: { value: "INVALID_SLUG" } });
    fireEvent.change(valueInput, { target: { value: secretVal } });
    fireEvent.click(saveBtn);
    expect(within(section).getByTestId("provider-secret-error")).toBeTruthy();
    expect(setSpy).not.toHaveBeenCalled();

    fireEvent.change(slugInput, { target: { value: "venice" } });
    fireEvent.change(valueInput, { target: { value: secretVal } });
    fireEvent.click(saveBtn);

    await waitFor(() => expect(setSpy).toHaveBeenCalledWith("provider.venice.apiKey", secretVal));

    const row = await within(section).findByTestId("provider-secret-row-provider.venice.apiKey");
    expect(within(row).getByText("Stored")).toBeTruthy();
    expect(document.body.textContent).not.toContain(secretVal);
    expect(document.body.innerHTML).not.toContain(secretVal);

    const mutationSnapshot = JSON.stringify(
      queryClient
        .getMutationCache()
        .getAll()
        .map((mutation) => mutation.state),
    );
    expect(mutationSnapshot).not.toContain(secretVal);

    const removeBtn = within(row).getByRole("button", { name: "Remove provider.venice.apiKey" });
    fireEvent.click(removeBtn);

    await waitFor(() => expect(removeSpy).toHaveBeenCalledWith("provider.venice.apiKey"));
    await waitFor(() => expect(within(row).getByText("Not set")).toBeTruthy());
    expect(document.body.textContent).not.toContain(secretVal);
  });

  it("supports dynamic provider.<slug>.apiKey directly in SecretField", async () => {
    const client = createMockClient();
    const setSpy = vi.spyOn(client.secrets, "set");
    const secretVal = "sk-openrouter-direct-secret-123";

    renderWithClient(
      <SecretField secret="provider.openrouter.apiKey" label="OpenRouter API key" />,
      client,
    );

    const input = await screen.findByLabelText("OpenRouter API key");
    fireEvent.change(input, { target: { value: secretVal } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() =>
      expect(setSpy).toHaveBeenCalledWith("provider.openrouter.apiKey", secretVal),
    );
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Remove OpenRouter API key" })).toBeTruthy(),
    );
    expect(document.body.textContent).not.toContain(secretVal);
  });

  it("matches SecretField copy to backend and omits unknown locations", async () => {
    const toastSuccess = vi.spyOn(toast, "success").mockReturnValue("t");
    try {
      let backend = "file";
      let isSet = true;
      const baseClient = createMockClient();
      const client = {
        ...baseClient,
        secrets: {
          status: vi.fn(async () => ({
            backend,
            keys: [{ key: "openai.apiKey" as const, set: isSet }],
          })),
          set: vi.fn(async () => {
            isSet = true;
          }),
          remove: vi.fn(async () => {
            isSet = false;
          }),
        },
      };

      const { unmount } = renderWithClient(
        <SecretField secret="openai.apiKey" label="OpenAI key" />,
        client,
      );

      const fileInput = (await screen.findByLabelText("OpenAI key")) as HTMLInputElement;
      await waitFor(() => {
        expect(fileInput.placeholder).toBe("•••••••• stored");
        expect(fileInput.placeholder.toLowerCase()).not.toContain("keychain");
        expect(fileInput.placeholder.toLowerCase()).not.toContain("data folder");
      });

      fireEvent.change(fileInput, { target: { value: "sk-file-test-123" } });
      fireEvent.click(screen.getByRole("button", { name: "Save" }));

      await waitFor(() =>
        expect(toastSuccess).toHaveBeenCalledWith("OpenAI key saved", {
          description: "Stored in this server's data folder.",
        }),
      );
      const fileToastDesc = String(toastSuccess.mock.calls[0]?.[1]?.description ?? "");
      expect(fileToastDesc.toLowerCase()).not.toContain("keychain");

      unmount();
      toastSuccess.mockClear();
      backend = "future-vault";
      isSet = true;

      renderWithClient(<SecretField secret="openai.apiKey" label="OpenAI key" />, client);

      const unknownInput = (await screen.findByLabelText("OpenAI key")) as HTMLInputElement;
      await waitFor(() => {
        expect(unknownInput.placeholder).toBe("•••••••• stored");
        expect(unknownInput.placeholder.toLowerCase()).not.toContain("keychain");
        expect(unknownInput.placeholder.toLowerCase()).not.toContain("data folder");
      });

      fireEvent.change(unknownInput, { target: { value: "sk-unknown-test-456" } });
      fireEvent.click(screen.getByRole("button", { name: "Save" }));

      await waitFor(() => expect(toastSuccess).toHaveBeenCalledWith("OpenAI key saved"));
      expect(toastSuccess.mock.calls[0]?.[1]?.description).toBeUndefined();
    } finally {
      toastSuccess.mockRestore();
    }
  });
});

describe("Bot Inspector Provider Bindings & Multi-Step Route panel", () => {
  it("locks Save when switching botId until the new bot's route query succeeds and keeps Save disabled on fetch error", async () => {
    const client = createMockClient();
    const setStepsSpy = vi.spyOn(client, "setBotRouteSteps");
    let resolveBotB: ((steps: BotRouteStepRecord[]) => void) | null = null;
    let rejectBotC: ((err: Error) => void) | null = null;

    vi.spyOn(client, "listBotRouteSteps").mockImplementation((targetBotId) => {
      if (targetBotId === "bot-a") {
        return Promise.resolve([
          {
            botId: "bot-a",
            routineKey: "",
            seq: 1,
            stepKey: "draft-a",
            slot: "bot_draft",
            bindingId: "default-claude",
            requiredCaps: [],
            paramsJson: "{}",
            createdAt: 1,
            updatedAt: 1,
          },
        ]);
      }
      if (targetBotId === "bot-b") {
        return new Promise<BotRouteStepRecord[]>((resolve) => {
          resolveBotB = resolve;
        });
      }
      return new Promise<BotRouteStepRecord[]>((_resolve, reject) => {
        rejectBotC = reject;
      });
    });

    renderWithClient(<BotRoutingSwitcher />, client);
    const panel = screen.getByTestId("bot-routing-panel");
    const saveBtn = () => within(panel).getByTestId("route-steps-save-btn") as HTMLButtonElement;

    expect(saveBtn().disabled).toBe(true);
    fireEvent.click(within(panel).getByText("Provider bindings & route steps"));

    await waitFor(() => expect(saveBtn().disabled).toBe(false));
    expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe(
      "draft-a",
    );

    fireEvent.click(screen.getByText("switch-bot-b"));
    expect(saveBtn().disabled).toBe(true);
    expect(within(panel).queryByTestId("route-step-0")).toBeNull();
    fireEvent.click(saveBtn());
    expect(setStepsSpy).not.toHaveBeenCalled();

    act(() => {
      resolveBotB?.([
        {
          botId: "bot-b",
          routineKey: "",
          seq: 1,
          stepKey: "draft-b",
          slot: "bot_draft",
          bindingId: "default-claude",
          requiredCaps: [],
          paramsJson: "{}",
          createdAt: 2,
          updatedAt: 2,
        },
      ]);
    });

    await waitFor(() => expect(saveBtn().disabled).toBe(false));
    expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe(
      "draft-b",
    );

    fireEvent.click(screen.getByText("switch-bot-c"));
    expect(saveBtn().disabled).toBe(true);

    act(() => {
      rejectBotC?.(new ApiRequestError(503, "db_unavailable", "Bot DB unavailable"));
    });

    await within(panel).findByText("Bot storage is temporarily unavailable.");
    expect(saveBtn().disabled).toBe(true);
    fireEvent.click(saveBtn());
    expect(setStepsSpy).not.toHaveBeenCalled();
  });

  it("preserves requiredCaps and unedited paramsJson fields when saving route steps", async () => {
    const client = createMockClient();
    await client.updateSettings({ providers: { httpEndpointHosts: ["api.venice.ai"] } });
    await client.upsertProviderBinding("venice-video", {
      harness: "http-media",
      model: "wan-2.6-image-to-video",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: "https://api.venice.ai/api/v1",
      adapter: "venice",
    });

    const refSha = "a".repeat(64);
    const nonMediaParams = JSON.stringify({ temperature: 0.25, styleHint: "concise" });
    const mediaParams = JSON.stringify({
      kind: "video",
      duration: "5s",
      resolution: "720p",
      aspectRatio: "16:9",
      audio: true,
      referenceImageSha256: refSha,
      budgetCeilingMicros: 500_000,
      estimatedCostMicros: 120_000,
    });

    await client.setBotRouteSteps("bot-preserve", {
      steps: [
        {
          seq: 1,
          stepKey: "draft",
          slot: "bot_draft",
          bindingId: "default-claude",
          requiredCaps: ["mcp", "read_local"],
          paramsJson: nonMediaParams,
        },
        {
          seq: 2,
          stepKey: "render",
          slot: "bot_media",
          bindingId: "venice-video",
          requiredCaps: ["media_render"],
          paramsJson: mediaParams,
        },
      ],
    });

    const setStepsSpy = vi.spyOn(client, "setBotRouteSteps");

    renderWithClient(<BotRoutingPanel botId="bot-preserve" />, client);
    const panel = screen.getByTestId("bot-routing-panel");
    fireEvent.click(within(panel).getByText("Provider bindings & route steps"));

    await within(panel).findByTestId("route-step-1");
    fireEvent.change(within(panel).getByTestId("route-step-duration-1"), {
      target: { value: "10s" },
    });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    await waitFor(() =>
      expect(setStepsSpy).toHaveBeenCalledWith("bot-preserve", {
        steps: [
          {
            seq: 1,
            stepKey: "draft",
            slot: "bot_draft",
            bindingId: "default-claude",
            requiredCaps: ["mcp", "read_local"],
            paramsJson: nonMediaParams,
          },
          {
            seq: 2,
            stepKey: "render",
            slot: "bot_media",
            bindingId: "venice-video",
            requiredCaps: ["media_render"],
            paramsJson: JSON.stringify({
              kind: "video",
              duration: "10s",
              resolution: "720p",
              aspectRatio: "16:9",
              audio: true,
              referenceImageSha256: refSha,
              budgetCeilingMicros: 500_000,
              estimatedCostMicros: 120_000,
            }),
          },
        ],
      }),
    );
  });

  it("ignores a slow GET started before a successful save so stale routes cannot overwrite saved steps", async () => {
    const client = createMockClient();
    const initialRecord: BotRouteStepRecord = {
      botId: "bot-race",
      routineKey: "",
      seq: 1,
      stepKey: "draft-v1",
      slot: "bot_draft",
      bindingId: "default-claude",
      requiredCaps: [],
      paramsJson: "{}",
      createdAt: 1,
      updatedAt: 1,
    };
    const savedRecord: BotRouteStepRecord = {
      ...initialRecord,
      stepKey: "draft-v2",
      updatedAt: 2,
    };

    let getCount = 0;
    let resolveSlowGet: ((steps: BotRouteStepRecord[]) => void) | null = null;
    const listStepsSpy = vi.spyOn(client, "listBotRouteSteps").mockImplementation(() => {
      getCount += 1;
      if (getCount === 1) {
        return Promise.resolve([initialRecord]);
      }
      return new Promise<BotRouteStepRecord[]>((resolve) => {
        resolveSlowGet = resolve;
      });
    });

    let resolveSave: ((steps: BotRouteStepRecord[]) => void) | null = null;
    vi.spyOn(client, "setBotRouteSteps").mockImplementation(
      () =>
        new Promise<BotRouteStepRecord[]>((resolve) => {
          resolveSave = resolve;
        }),
    );

    renderWithClient(<BotRoutingPanel botId="bot-race" />, client);
    const panel = screen.getByTestId("bot-routing-panel") as HTMLDetailsElement;
    const summary = within(panel).getByText("Provider bindings & route steps");
    fireEvent.click(summary);

    const stepKeyInput = (await within(panel).findByTestId("route-step-key-0")) as HTMLInputElement;
    expect(stepKeyInput.value).toBe("draft-v1");

    fireEvent.change(stepKeyInput, { target: { value: "draft-v2" } });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    // Start a slow GET while the save PUT is still in flight by collapsing and re-opening.
    fireEvent.click(summary);
    await waitFor(() => expect(panel.open).toBe(false));
    fireEvent.click(summary);
    await waitFor(() => expect(panel.open).toBe(true));
    await waitFor(() => expect(listStepsSpy).toHaveBeenCalledTimes(2));

    // The save PUT finishes before the slow GET resolves.
    act(() => {
      resolveSave?.([savedRecord]);
    });

    await waitFor(() => {
      expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe(
        "draft-v2",
      );
      expect(
        (within(panel).getByTestId("route-steps-save-btn") as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    // Now the stale GET from before the save finally resolves with old data.
    await act(async () => {
      resolveSlowGet?.([initialRecord]);
      await Promise.resolve();
    });

    expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe(
      "draft-v2",
    );
    expect((within(panel).getByTestId("route-steps-save-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );
  });
});

describe("HTTP client routes for dynamic secrets, bindings, and route steps", () => {
  it("calls the exact server REST endpoints and parses responses", async () => {
    const calls: Array<{ url: string; method: string; body?: string }> = [];
    const sampleBinding = {
      bindingId: "venice-media",
      harness: "http-media",
      model: "wan-2.6",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: "https://api.venice.ai/api/v1",
      adapter: "venice",
    };
    const sampleStep = {
      botId: "bot-1",
      routineKey: "daily",
      seq: 1,
      stepKey: "media",
      slot: "bot_media",
      bindingId: "venice-media",
      requiredCaps: [],
      paramsJson: '{"kind":"image"}',
      createdAt: 1,
      updatedAt: 2,
    };

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      calls.push({ url, method, body: typeof init?.body === "string" ? init.body : undefined });
      const jsonResponse = (data: unknown) =>
        new Response(JSON.stringify(data), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      if (url.endsWith("/api/secrets") && method === "GET") {
        return jsonResponse({
          backend: "keyring",
          keys: [{ key: "openai.apiKey", set: false }],
          providerKeys: [{ key: "provider.venice.apiKey", set: true }],
        });
      }
      if (url.includes("/api/secrets/provider.venice.apiKey")) {
        return jsonResponse({ ok: true });
      }
      if (url.endsWith("/api/bots/provider-bindings") && method === "GET") {
        return jsonResponse({ bindings: [sampleBinding] });
      }
      if (url.endsWith("/api/bots/provider-bindings/venice-media") && method === "PUT") {
        return jsonResponse({ ...sampleBinding, affectedBots: [] });
      }
      if (url.includes("/api/bots/bot-1/route-steps")) {
        return jsonResponse({ steps: [sampleStep] });
      }
      return new Response("not found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    const httpClient = createHttpClient("http://127.0.0.1:4100");
    const status = await httpClient.secrets.status();
    expect(status.providerKeys).toEqual([{ key: "provider.venice.apiKey", set: true }]);

    await httpClient.secrets.set("provider.venice.apiKey", "sk-test");
    await httpClient.secrets.remove("provider.venice.apiKey");

    const bindings = await httpClient.listProviderBindings();
    expect(bindings).toEqual([sampleBinding]);

    const upserted = await httpClient.upsertProviderBinding("venice-media", {
      harness: "http-media",
      model: "wan-2.6",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: "https://api.venice.ai/api/v1",
      adapter: "venice",
    });
    expect(upserted.bindingId).toBe("venice-media");

    const listed = await httpClient.listBotRouteSteps("bot-1", "daily");
    expect(listed).toEqual([sampleStep]);

    const saved = await httpClient.setBotRouteSteps("bot-1", {
      routineKey: "daily",
      steps: [
        {
          seq: 1,
          stepKey: "media",
          slot: "bot_media",
          bindingId: "venice-media",
          paramsJson: '{"kind":"image"}',
        },
      ],
    });
    expect(saved).toEqual([sampleStep]);

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://127.0.0.1:4100/api/secrets",
      "PUT http://127.0.0.1:4100/api/secrets/provider.venice.apiKey",
      "DELETE http://127.0.0.1:4100/api/secrets/provider.venice.apiKey",
      "GET http://127.0.0.1:4100/api/bots/provider-bindings",
      "PUT http://127.0.0.1:4100/api/bots/provider-bindings/venice-media",
      "GET http://127.0.0.1:4100/api/bots/bot-1/route-steps?routineKey=daily",
      "PUT http://127.0.0.1:4100/api/bots/bot-1/route-steps",
    ]);
  });
});
