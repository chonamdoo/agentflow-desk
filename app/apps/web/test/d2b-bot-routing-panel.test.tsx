import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { buildBotScopedBindingId, getBotRoutingCopy } from "@/components/bots/bot-routing-copy";
import { BotRoutingPanel } from "@/components/bots/bot-routing-panel";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

async function openRoutingPanel(lang: "en" | "ko" = "en") {
  const panel = screen.getByTestId("bot-routing-panel");
  const title =
    lang === "ko" ? "프로바이더 바인딩과 라우트 단계" : "Provider bindings & route steps";
  fireEvent.click(within(panel).getByText(title));
  await within(panel).findByTestId("bot-bindings-list");
  return panel;
}

beforeEach(() => {
  localStorage.clear();
  act(() => useLocaleStore.getState().setLanguage("en"));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("D2-B BotRoutingPanel UX overhaul", () => {
  it("exposes bot_turn alongside bot_draft, bot_polish, and bot_media with localized role labels", async () => {
    const client = createMockClient();
    const setStepsSpy = vi.spyOn(client, "setBotRouteSteps");

    renderWithClient(<BotRoutingPanel botId="bot-slot-check" />, client);
    const panel = await openRoutingPanel("en");

    fireEvent.click(within(panel).getByTestId("route-step-add-btn"));
    const slotSelect = within(panel).getByTestId("route-step-slot-0") as HTMLSelectElement;
    const optionValues = Array.from(slotSelect.options).map((option) => option.value);
    const enLabels = Array.from(slotSelect.options).map((option) => option.textContent);

    expect(optionValues).toEqual(["bot_turn", "bot_draft", "bot_polish", "bot_media"]);
    expect(enLabels).toEqual([
      "Default turn (bot_turn)",
      "Drafting (bot_draft)",
      "Review & polish (bot_polish)",
      "Media generation (bot_media)",
    ]);

    act(() => useLocaleStore.getState().setLanguage("ko"));
    const koLabels = Array.from(slotSelect.options).map((option) => option.textContent);
    expect(koLabels).toEqual([
      "기본 실행 (bot_turn)",
      "초안 작성 (bot_draft)",
      "검토·다듬기 (bot_polish)",
      "미디어 생성 (bot_media)",
    ]);

    fireEvent.change(slotSelect, { target: { value: "bot_turn" } });
    fireEvent.change(within(panel).getByTestId("route-step-binding-0"), {
      target: { value: "default-claude" },
    });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    await waitFor(() =>
      expect(setStepsSpy).toHaveBeenCalledWith("bot-slot-check", {
        steps: [
          {
            seq: 1,
            stepKey: "step-1",
            slot: "bot_turn",
            bindingId: "default-claude",
            paramsJson: "{}",
          },
        ],
      }),
    );
  });

  it("initializes added steps with empty bindingId and blocks saving until a binding is chosen", async () => {
    const client = createMockClient();
    const setStepsSpy = vi.spyOn(client, "setBotRouteSteps");

    renderWithClient(<BotRoutingPanel botId="bot-explicit-binding" />, client);
    const panel = await openRoutingPanel("en");

    fireEvent.click(within(panel).getByTestId("route-step-add-btn"));

    const bindingSelect = within(panel).getByTestId("route-step-binding-0") as HTMLSelectElement;
    expect(bindingSelect.value).toBe("");

    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));
    expect(within(panel).getByTestId("route-steps-error").textContent).toBe(
      "Select a provider binding for every step.",
    );
    expect(setStepsSpy).not.toHaveBeenCalled();

    fireEvent.change(bindingSelect, { target: { value: "default-claude" } });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    await waitFor(() => expect(setStepsSpy).toHaveBeenCalledTimes(1));
  });

  it("shows shared-binding warning when editing an existing binding in place and clears it for new IDs", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const client = createMockClient();

    renderWithClient(<BotRoutingPanel botId="bot-shared-warn" />, client);
    const panel = await openRoutingPanel("ko");

    expect(within(panel).queryByTestId("binding-shared-warning")).toBeNull();
    expect(within(panel).queryByTestId("binding-save-bot-copy-btn")).toBeNull();

    fireEvent.click(within(panel).getByText("default-claude"));

    const warning = within(panel).getByTestId("binding-shared-warning");
    expect(warning.textContent).toContain("default-claude");
    expect(warning.textContent).toContain("승인 요청이 무효가 됩니다");
    expect(within(panel).getByTestId("binding-save-bot-copy-btn").textContent).toBe(
      "이 봇 전용 복사본 만들기",
    );

    fireEvent.change(within(panel).getByTestId("binding-id-input"), {
      target: { value: "brand-new-binding" },
    });
    expect(within(panel).queryByTestId("binding-shared-warning")).toBeNull();
    expect(within(panel).queryByTestId("binding-save-bot-copy-btn")).toBeNull();

    fireEvent.change(within(panel).getByTestId("binding-id-input"), {
      target: { value: "default-claude" },
    });
    expect(within(panel).getByTestId("binding-shared-warning")).toBeTruthy();
  });

  it("saves a bot-only copy under a new bot-scoped bindingId without overwriting the shared binding", async () => {
    const client = createMockClient();
    await client.upsertProviderBinding("shared-ollama", {
      harness: "ollama",
      model: "llama3.3",
      authMode: "none",
      vaultRef: null,
      endpoint: "http://127.0.0.1:11434",
    });
    const upsertSpy = vi.spyOn(client, "upsertProviderBinding");

    renderWithClient(<BotRoutingPanel botId="bot-alpha" />, client);
    const panel = await openRoutingPanel("en");

    fireEvent.click(within(panel).getByText("shared-ollama"));
    expect(within(panel).getByTestId("binding-shared-warning")).toBeTruthy();

    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "qwen2.5:14b" },
    });
    fireEvent.click(within(panel).getByTestId("binding-save-bot-copy-btn"));

    await waitFor(() => expect(upsertSpy).toHaveBeenCalledTimes(1));
    const [calledBindingId, calledPayload] = upsertSpy.mock.calls[0] ?? [];
    expect(calledBindingId).toBe("bot-alpha-ollama-qwen25");
    expect(calledBindingId).not.toBe("shared-ollama");
    expect(calledPayload).toEqual({
      harness: "ollama",
      model: "qwen2.5:14b",
      authMode: "none",
      vaultRef: null,
      endpoint: "http://127.0.0.1:11434",
    });

    const bindingsAfter = await client.listProviderBindings();
    const originalShared = bindingsAfter.find((item) => item.bindingId === "shared-ollama");
    const botCopy = bindingsAfter.find((item) => item.bindingId === "bot-alpha-ollama-qwen25");
    expect(originalShared?.model).toBe("llama3.3");
    expect(botCopy?.model).toBe("qwen2.5:14b");

    expect((within(panel).getByTestId("binding-id-input") as HTMLInputElement).value).toBe(
      "bot-alpha-ollama-qwen25",
    );
    expect(within(panel).getByTestId("binding-form-notice").textContent).toContain(
      "bot-alpha-ollama-qwen25",
    );
    expect(within(panel).queryByTestId("binding-shared-warning")).toBeNull();
  });

  it("does not send accountId when an account-linked binding is edited and the link survives", async () => {
    const client = createMockClient();
    await client.upsertProviderBinding("linked-codex", {
      harness: "codex",
      model: "gpt-6.2",
      authMode: "host_cli_login",
      accountId: "acc-linked",
    });
    const upsertSpy = vi.spyOn(client, "upsertProviderBinding");

    renderWithClient(<BotRoutingPanel botId="bot-linked" />, client);
    const panel = await openRoutingPanel("en");

    fireEvent.click(within(panel).getByText("linked-codex"));
    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "gpt-6.3" },
    });
    fireEvent.submit(within(panel).getByTestId("binding-model-input").closest("form") as Element);

    await waitFor(() => expect(upsertSpy).toHaveBeenCalledTimes(1));
    const [calledBindingId, calledPayload] = upsertSpy.mock.calls[0] ?? [];
    expect(calledBindingId).toBe("linked-codex");
    expect(calledPayload).not.toHaveProperty("accountId");
    const saved = (await client.listProviderBindings()).find(
      (item) => item.bindingId === "linked-codex",
    );
    expect(saved?.accountId).toBe("acc-linked");
    expect(saved?.model).toBe("gpt-6.3");
  });

  it("offers a newly registered provider by its display name and saves its id", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      providers: [
        {
          id: "claude",
          botBindingHarness: "claude-code",
          displayName: "Claude",
          aliases: ["claude-code"],
        },
        { id: "codex", displayName: "Codex", aliases: [] },
        { id: "agy", displayName: "Antigravity", aliases: ["antigravity"] },
        {
          id: "new-cli",
          displayName: "New CLI",
          aliases: ["new-cli-alias"],
          loginCommand: "new-cli login",
          loginDeferredToSession: false,
        },
        {
          id: "deferred-cli",
          displayName: "Deferred CLI",
          loginCommand: null,
          loginDeferredToSession: true,
        },
        {
          id: "local-cli",
          displayName: "Local CLI",
          loginCommand: null,
          loginDeferredToSession: false,
        },
      ],
    });
    await client.upsertProviderBinding("b-unlisted", {
      harness: "never-heard-of",
      model: "default",
      authMode: "none",
    });
    const upsertSpy = vi.spyOn(client, "upsertProviderBinding");

    renderWithClient(<BotRoutingPanel botId="bot-new-provider" />, client);
    const panel = await openRoutingPanel("en");
    const select = within(panel).getByTestId("binding-harness-select") as HTMLSelectElement;
    const options = () =>
      Array.from(select.options).map((option) => [option.value, option.textContent]);

    await waitFor(() =>
      expect(options()).toEqual([
        ["claude-code", "Claude"],
        ["codex", "Codex"],
        ["agy", "Antigravity"],
        ["new-cli", "New CLI"],
        ["deferred-cli", "Deferred CLI"],
        ["local-cli", "Local CLI"],
        ["ollama", "ollama"],
        ["lmstudio", "lmstudio"],
        ["acp", "acp"],
        ["openai-compat", "openai-compat"],
        ["http-media", "http-media"],
      ]),
    );
    const list = within(panel).getByTestId("bot-bindings-list");
    expect(within(list).getByText("Claude · claude-sonnet-4-6")).toBeTruthy();
    expect(within(list).getByText("never-heard-of · default")).toBeTruthy();

    fireEvent.change(within(panel).getByTestId("binding-id-input"), {
      target: { value: "b-new" },
    });
    fireEvent.change(select, { target: { value: "new-cli" } });
    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "default" },
    });
    fireEvent.submit(within(panel).getByTestId("binding-model-input").closest("form") as Element);
    await waitFor(() => expect(upsertSpy).toHaveBeenCalledTimes(1));
    expect(upsertSpy.mock.calls[0]?.[1]).toMatchObject({
      harness: "new-cli",
      authMode: "host_cli_login",
    });

    const signIn = within(panel).getByTestId("binding-auth-mode-select") as HTMLSelectElement;
    for (const [harness, authMode] of [
      ["local-cli", "none"],
      ["codex", "host_cli_login"],
      ["local-cli", "none"],
      ["deferred-cli", "host_cli_login"],
    ] as const) {
      fireEvent.change(select, { target: { value: harness } });
      expect(signIn.value, harness).toBe(authMode);
    }

    fireEvent.change(within(panel).getByTestId("binding-id-input"), {
      target: { value: "b-local" },
    });
    fireEvent.change(select, { target: { value: "local-cli" } });
    fireEvent.submit(within(panel).getByTestId("binding-model-input").closest("form") as Element);
    await waitFor(() => expect(upsertSpy).toHaveBeenCalledTimes(2));
    expect(upsertSpy.mock.calls[1]?.[1]).toMatchObject({ harness: "local-cli", authMode: "none" });

    fireEvent.click(within(panel).getByTestId("route-step-add-btn"));
    const stepBinding = within(panel).getByTestId("route-step-binding-0") as HTMLSelectElement;
    await waitFor(() =>
      expect(Array.from(stepBinding.options, (option) => option.textContent)).toEqual(
        expect.arrayContaining([
          "b-new (New CLI)",
          "b-local (Local CLI)",
          "b-unlisted (never-heard-of)",
        ]),
      ),
    );
  });

  it("applies quick role presets cleanly with empty bindings and keeps existing testids intact", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const client = createMockClient();
    const setStepsSpy = vi.spyOn(client, "setBotRouteSteps");

    renderWithClient(<BotRoutingPanel botId="bot-presets" />, client);
    const panel = await openRoutingPanel("ko");

    fireEvent.click(within(panel).getByTestId("route-preset-single-turn"));
    expect(within(panel).getByTestId("route-steps-list")).toBeTruthy();
    expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe("turn");
    expect((within(panel).getByTestId("route-step-slot-0") as HTMLSelectElement).value).toBe(
      "bot_turn",
    );
    expect((within(panel).getByTestId("route-step-binding-0") as HTMLSelectElement).value).toBe("");

    fireEvent.click(within(panel).getByTestId("route-preset-draft-polish"));
    expect((within(panel).getByTestId("route-step-key-0") as HTMLInputElement).value).toBe("draft");
    expect((within(panel).getByTestId("route-step-slot-0") as HTMLSelectElement).value).toBe(
      "bot_draft",
    );
    expect((within(panel).getByTestId("route-step-binding-0") as HTMLSelectElement).value).toBe("");
    expect((within(panel).getByTestId("route-step-key-1") as HTMLInputElement).value).toBe(
      "polish",
    );
    expect((within(panel).getByTestId("route-step-slot-1") as HTMLSelectElement).value).toBe(
      "bot_polish",
    );
    expect((within(panel).getByTestId("route-step-binding-1") as HTMLSelectElement).value).toBe("");

    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));
    expect(within(panel).getByTestId("route-steps-error").textContent).toBe(
      "모든 단계에 프로바이더 바인딩을 선택하세요.",
    );
    expect(setStepsSpy).not.toHaveBeenCalled();

    fireEvent.change(within(panel).getByTestId("route-step-binding-0"), {
      target: { value: "default-claude" },
    });
    fireEvent.change(within(panel).getByTestId("route-step-binding-1"), {
      target: { value: "default-claude" },
    });
    fireEvent.click(within(panel).getByTestId("route-steps-save-btn"));

    await waitFor(() =>
      expect(setStepsSpy).toHaveBeenCalledWith("bot-presets", {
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
            stepKey: "polish",
            slot: "bot_polish",
            bindingId: "default-claude",
            paramsJson: "{}",
          },
        ],
      }),
    );
  });

  it("generates unique bot-scoped binding IDs on collision and adheres to ADR-0003 Korean copy", () => {
    const first = buildBotScopedBindingId(
      "bot_0195a3f2-1234-5678-9abc-def012345678",
      "claude-code",
      "claude-sonnet-4-6",
      new Set(["default-claude"]),
    );
    expect(first).toBe("abc-def012345678-claude-code-claude");
    expect(first.length).toBeLessThanOrEqual(128);

    const second = buildBotScopedBindingId(
      "bot-alpha",
      "ollama",
      "qwen2.5:14b",
      new Set(["bot-alpha-ollama-qwen25"]),
    );
    expect(second).toBe("bot-alpha-ollama-qwen25-2");

    const koCopy = getBotRoutingCopy("ko");
    const allKoStrings = [
      ...Object.values(koCopy.slotLabels),
      ...Object.values(koCopy.presetLabels),
      koCopy.presetsHeading,
      koCopy.saveBotCopyButton,
      koCopy.sharedBindingWarning("default-claude"),
      koCopy.botCopySavedNotice("bot-alpha-ollama-qwen25"),
    ].join(" ");

    for (const forbidden of [
      "공급자",
      "제어기",
      "병합",
      "유휴",
      "당신",
      "전역 정지",
      "금고",
      "스냅숏",
    ]) {
      expect(allKoStrings).not.toContain(forbidden);
    }
  });
});
