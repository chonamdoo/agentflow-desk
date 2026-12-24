import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotRoutingPanel } from "@/components/bots/bot-routing-panel";
import { SecretField } from "@/components/settings/secret-field";
import { ProviderSettings } from "@/components/settings/sections-core";
import { ApiRequestError, type BotRouteStepRecord } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES } from "@/lib/i18n";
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
  it("validates invalid hostnames and persists valid add/remove via PATCH /api/settings", async () => {
    const client = createMockClient();
    const updateSpy = vi.spyOn(client, "updateSettings");

    renderWithClient(<ProviderSettings />, client, { withRouter: true });

    await screen.findByTestId("provider-toggle-opencode");
    const section = await screen.findByTestId("http-endpoint-hosts-section");
    const input = within(section).getByTestId("http-endpoint-host-input");
    const addBtn = within(section).getByTestId("http-endpoint-host-add");

    for (const invalid of [
      "*.venice.ai",
      "https://api.venice.ai",
      "printer.local",
      "box.ts.net",
      "api.venice.ai:443",
    ]) {
      fireEvent.change(input, { target: { value: invalid } });
      fireEvent.click(addBtn);
      expect(within(section).getByTestId("http-endpoint-host-error")).toBeTruthy();
      expect(updateSpy).not.toHaveBeenCalled();
    }

    fireEvent.change(input, { target: { value: "api.venice.ai" } });
    fireEvent.click(addBtn);

    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith({
        providers: { httpEndpointHosts: ["api.venice.ai"] },
      }),
    );

    const hostChip = await within(section).findByTestId("http-endpoint-host-api.venice.ai");
    expect(hostChip.textContent).toContain("api.venice.ai");
    await waitFor(() => expect(addBtn).toHaveProperty("disabled", false));

    fireEvent.change(input, { target: { value: "api.venice.ai" } });
    fireEvent.click(addBtn);
    expect(within(section).getByTestId("http-endpoint-host-error")).toBeTruthy();
    expect(updateSpy).toHaveBeenCalledTimes(1);

    const removeBtn = within(hostChip).getByRole("button", { name: "Remove api.venice.ai" });
    fireEvent.click(removeBtn);

    await waitFor(() =>
      expect(updateSpy).toHaveBeenLastCalledWith({
        providers: { httpEndpointHosts: [] },
      }),
    );
    await waitFor(() =>
      expect(within(section).queryByTestId("http-endpoint-host-api.venice.ai")).toBeNull(),
    );
  });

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

  it("disables both provider slug and API key inputs while secrets.set is pending", async () => {
    const client = createMockClient();
    const originalSet = client.secrets.set.bind(client.secrets);
    let releaseSet: (() => void) | null = null;
    vi.spyOn(client.secrets, "set").mockImplementation((key, value) => {
      return new Promise((resolve, reject) => {
        releaseSet = () => {
          void originalSet(key, value).then(resolve, reject);
        };
      });
    });

    renderWithClient(<ProviderSettings />, client, { withRouter: true });

    const section = await screen.findByTestId("provider-secret-keys-section");
    const slugInput = within(section).getByTestId("provider-secret-slug-input") as HTMLInputElement;
    const valueInput = within(section).getByTestId(
      "provider-secret-value-input",
    ) as HTMLInputElement;
    const saveBtn = within(section).getByTestId("provider-secret-save-btn") as HTMLButtonElement;

    fireEvent.change(slugInput, { target: { value: "venice" } });
    fireEvent.change(valueInput, { target: { value: "sk-pending-save-secret" } });
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(slugInput.disabled).toBe(true);
      expect(valueInput.disabled).toBe(true);
      expect(saveBtn.disabled).toBe(true);
    });

    act(() => {
      releaseSet?.();
    });

    await waitFor(() => {
      expect(slugInput.disabled).toBe(false);
      expect(valueInput.disabled).toBe(false);
      expect(saveBtn.disabled).toBe(false);
    });
    expect(slugInput.value).toBe("");
    expect(valueInput.value).toBe("");
  });
});

describe("Bot Inspector Provider Bindings & Multi-Step Route panel", () => {
  it("registers an http-media binding and saves a draft -> media video route", async () => {
    const client = createMockClient();
    await client.updateSettings({ providers: { httpEndpointHosts: ["api.venice.ai"] } });
    const upsertSpy = vi.spyOn(client, "upsertProviderBinding");
    const setStepsSpy = vi.spyOn(client, "setBotRouteSteps");

    renderWithClient(<BotRoutingPanel botId="bot-media" />, client);

    const panel = screen.getByTestId("bot-routing-panel");
    fireEvent.click(within(panel).getByText("Provider bindings & route steps"));

    await within(panel).findByTestId("bot-bindings-list");

    fireEvent.change(within(panel).getByTestId("binding-id-input"), {
      target: { value: "venice-video" },
    });
    fireEvent.change(within(panel).getByTestId("binding-harness-select"), {
      target: { value: "http-media" },
    });
    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "wan-2.6-image-to-video" },
    });
    fireEvent.change(within(panel).getByTestId("binding-adapter-input"), {
      target: { value: "venice" },
    });
    fireEvent.change(within(panel).getByTestId("binding-endpoint-input"), {
      target: { value: "https://api.venice.ai/api/v1" },
    });
    fireEvent.change(within(panel).getByTestId("binding-vault-ref-input"), {
      target: { value: "vault:provider.venice.apiKey" },
    });
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));

    await waitFor(() =>
      expect(upsertSpy).toHaveBeenCalledWith("venice-video", {
        harness: "http-media",
        model: "wan-2.6-image-to-video",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: "https://api.venice.ai/api/v1",
        adapter: "venice",
      }),
    );
    await within(panel).findByText("venice-video");

    const addStepBtn = within(panel).getByTestId("route-step-add-btn");
    fireEvent.click(addStepBtn);
    fireEvent.click(addStepBtn);

    fireEvent.change(within(panel).getByTestId("route-step-key-0"), {
      target: { value: "draft" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-slot-0"), {
      target: { value: "bot_draft" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-binding-0"), {
      target: { value: "default-claude" },
    });

    fireEvent.change(within(panel).getByTestId("route-step-key-1"), {
      target: { value: "render" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-slot-1"), {
      target: { value: "bot_media" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-binding-1"), {
      target: { value: "venice-video" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-media-kind-1"), {
      target: { value: "video" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-duration-1"), {
      target: { value: "5s" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-resolution-1"), {
      target: { value: "720p" },
    });
    fireEvent.click(within(panel).getByTestId("route-step-audio-1"));
    fireEvent.change(within(panel).getByTestId("route-step-budget-1"), {
      target: { value: "500000" },
    });

    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    await waitFor(() =>
      expect(setStepsSpy).toHaveBeenCalledWith("bot-media", {
        steps: [
          {
            seq: 1,
            stepKey: "draft",
            slot: "bot_draft",
            bindingId: "default-claude",
            paramsJson: "{}",
          },
          {
            seq: 2,
            stepKey: "render",
            slot: "bot_media",
            bindingId: "venice-video",
            paramsJson: JSON.stringify({
              kind: "video",
              duration: "5s",
              resolution: "720p",
              audio: true,
              budgetCeilingMicros: 500_000,
            }),
          },
        ],
      }),
    );
  });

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

  it("preserves endpoint when editing an ollama provider binding", async () => {
    const client = createMockClient();
    await client.upsertProviderBinding("local-ollama", {
      harness: "ollama",
      model: "llama3.3",
      authMode: "none",
      vaultRef: null,
      endpoint: "http://127.0.0.1:11434",
    });
    const upsertSpy = vi.spyOn(client, "upsertProviderBinding");

    renderWithClient(<BotRoutingPanel botId="bot-ollama" />, client);
    const panel = screen.getByTestId("bot-routing-panel");
    fireEvent.click(within(panel).getByText("Provider bindings & route steps"));

    const bindingBtn = await within(panel).findByText("local-ollama");
    fireEvent.click(bindingBtn);

    const endpointInput = within(panel).getByTestId("binding-endpoint-input") as HTMLInputElement;
    expect(endpointInput.value).toBe("http://127.0.0.1:11434");

    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "qwen2.5:14b" },
    });
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));

    await waitFor(() =>
      expect(upsertSpy).toHaveBeenCalledWith("local-ollama", {
        harness: "ollama",
        model: "qwen2.5:14b",
        authMode: "none",
        vaultRef: null,
        endpoint: "http://127.0.0.1:11434",
      }),
    );
  });

  it("renders Korean client validation and server API errors without raw English messages", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const client = createMockClient();

    renderWithClient(<BotRoutingPanel botId="bot-ko-errors" />, client);
    const panel = screen.getByTestId("bot-routing-panel");
    fireEvent.click(within(panel).getByText("프로바이더 바인딩과 라우트 단계"));
    await within(panel).findByTestId("bot-bindings-list");

    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    expect(within(panel).getByTestId("binding-form-error").textContent).toBe(
      "바인딩 ID를 입력하세요.",
    );

    fireEvent.change(within(panel).getByTestId("binding-id-input"), {
      target: { value: "venice-media" },
    });
    fireEvent.change(within(panel).getByTestId("binding-harness-select"), {
      target: { value: "http-media" },
    });
    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "wan-2.6" },
    });
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    expect(within(panel).getByTestId("binding-form-error").textContent).toBe(
      "http-media 하네스에는 어댑터를 입력해야 합니다.",
    );

    vi.spyOn(client, "upsertProviderBinding").mockRejectedValueOnce(
      new ApiRequestError(400, "endpoint_not_allowed", "endpoint host not allowed"),
    );
    fireEvent.change(within(panel).getByTestId("binding-adapter-input"), {
      target: { value: "venice" },
    });
    fireEvent.change(within(panel).getByTestId("binding-endpoint-input"), {
      target: { value: "https://api.venice.ai/api/v1" },
    });
    fireEvent.change(within(panel).getByTestId("binding-vault-ref-input"), {
      target: { value: "vault:provider.venice.apiKey" },
    });
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));

    await waitFor(() =>
      expect(within(panel).getByTestId("binding-form-error").textContent).toBe(
        "허용되지 않은 엔드포인트 호스트입니다. 설정의 HTTP 엔드포인트 허용 호스트에 추가하거나 루프백 주소를 사용하세요.",
      ),
    );

    fireEvent.click(within(panel).getByTestId("route-step-add-btn"));
    fireEvent.change(within(panel).getByTestId("route-step-key-0"), {
      target: { value: "   " },
    });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));
    expect(within(panel).getByTestId("route-steps-error").textContent).toBe(
      "모든 단계에 단계 키를 입력하세요.",
    );

    vi.spyOn(client, "setBotRouteSteps").mockRejectedValueOnce(
      new ApiRequestError(400, "queued_video_must_be_tail", "video must be tail"),
    );
    fireEvent.change(within(panel).getByTestId("route-step-key-0"), {
      target: { value: "draft" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-binding-0"), {
      target: { value: "default-claude" },
    });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    await waitFor(() =>
      expect(within(panel).getByTestId("route-steps-error").textContent).toBe(
        "비동기 비디오 단계는 라우트의 마지막 단계여야 합니다.",
      ),
    );
  });

  it("preserves unsaved route step edits when UI language changes", async () => {
    const client = createMockClient();
    await client.setBotRouteSteps("bot-lang", {
      steps: [
        {
          seq: 1,
          stepKey: "draft-initial",
          slot: "bot_draft",
          bindingId: "default-claude",
          paramsJson: "{}",
        },
      ],
    });
    const listStepsSpy = vi.spyOn(client, "listBotRouteSteps");

    renderWithClient(<BotRoutingPanel botId="bot-lang" />, client);
    const panel = screen.getByTestId("bot-routing-panel");
    fireEvent.click(within(panel).getByText("Provider bindings & route steps"));

    const stepKeyInput = (await within(panel).findByTestId("route-step-key-0")) as HTMLInputElement;
    expect(stepKeyInput.value).toBe("draft-initial");
    expect(listStepsSpy).toHaveBeenCalledTimes(1);

    fireEvent.change(stepKeyInput, { target: { value: "draft-unsaved-edit" } });
    fireEvent.click(within(panel).getByTestId("route-step-add-btn"));
    expect(within(panel).getByTestId("route-step-1")).toBeTruthy();

    act(() => useLocaleStore.getState().setLanguage("ko"));

    expect(within(panel).getByText("프로바이더 바인딩과 라우트 단계")).toBeTruthy();
    expect(listStepsSpy).toHaveBeenCalledTimes(1);
    expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe(
      "draft-unsaved-edit",
    );
    expect(within(panel).getByTestId("route-step-1")).toBeTruthy();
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

describe("EN/KO i18n and ADR-0003 terminology", () => {
  it("renders HTTP hosts, Provider API keys, and Bot Routing in English and Korean with ADR-0003 terms", async () => {
    const client = createMockClient();

    const enView = renderWithClient(
      <>
        <ProviderSettings />
        <BotRoutingPanel botId="bot-i18n" />
      </>,
      client,
      { withRouter: true },
    );

    expect(await screen.findByText("HTTP endpoint allowed hosts")).toBeTruthy();
    expect(screen.getByText("Provider API keys")).toBeTruthy();
    expect(screen.getByText("Provider bindings & route steps")).toBeTruthy();
    enView.unmount();

    act(() => useLocaleStore.getState().setLanguage("ko"));

    renderWithClient(
      <>
        <ProviderSettings />
        <BotRoutingPanel botId="bot-i18n" />
      </>,
      client,
      { withRouter: true },
    );

    expect(await screen.findByText("HTTP 엔드포인트 허용 호스트")).toBeTruthy();
    expect(screen.getByText("프로바이더 API 키")).toBeTruthy();
    expect(screen.getByText("프로바이더 바인딩과 라우트 단계")).toBeTruthy();
    expect(MESSAGES.ko["bots.routing.title"]).not.toContain(" · ");

    const forbiddenKoTerms = [
      "공급자",
      "제어기",
      "병합",
      "유휴",
      "당신",
      "전역 정지",
      "금고",
      "스냅숏",
    ];
    const newKoTexts = Object.entries(MESSAGES.ko)
      .filter(
        ([key]) =>
          key.startsWith("settings.httpHosts.") ||
          key.startsWith("settings.providerKeys.") ||
          key.startsWith("settings.secrets.") ||
          key.startsWith("bots.routing."),
      )
      .map(([, value]) => value)
      .join(" ");

    expect(newKoTexts).toContain("프로바이더");
    expect(newKoTexts).toContain("시크릿");
    for (const forbidden of forbiddenKoTerms) {
      expect(newKoTexts).not.toContain(forbidden);
    }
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
