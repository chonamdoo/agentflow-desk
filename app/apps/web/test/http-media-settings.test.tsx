import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotRoutingPanel } from "@/components/bots/bot-routing-panel";
import { SecretField } from "@/components/settings/secret-field";
import { ProviderSettings } from "@/components/settings/sections-core";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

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
});

describe("Dynamic Provider API Keys settings & SecretField", () => {
  it("saves and clears provider.<slug>.apiKey without ever rendering the secret value", async () => {
    const client = createMockClient();
    const setSpy = vi.spyOn(client.secrets, "set");
    const removeSpy = vi.spyOn(client.secrets, "remove");
    const secretVal = "sk-venice-never-render-this-secret-987654";

    renderWithClient(<ProviderSettings />, client, { withRouter: true });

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
            seq: 0,
            stepKey: "draft",
            slot: "bot_draft",
            bindingId: "default-claude",
            paramsJson: "{}",
          },
          {
            seq: 1,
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
    expect(screen.getByText("프로바이더 바인딩 · 라우트 단계")).toBeTruthy();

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
      routineKey: "default",
      seq: 0,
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
        return jsonResponse({ binding: sampleBinding });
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
          seq: 0,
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
