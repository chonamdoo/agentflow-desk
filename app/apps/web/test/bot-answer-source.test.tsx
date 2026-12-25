import type { BotAnswerChange, BotAnsweredBy } from "@codeden/contracts/bots";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotAnswerView } from "@/components/bots/bot-answer";
import { BotRoutingPanel } from "@/components/bots/bot-routing-panel";
import { mapApiBotToRosterItem, mergeBotDetailIntoRosterItem } from "@/components/bots/bots-api";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const CODEX: BotAnsweredBy = {
  source: "default",
  provider: "codex",
  providerLabel: "Codex",
  model: null,
  accountId: null,
};
const UNSEEN: BotAnsweredBy = {
  source: "binding",
  provider: "never-seen",
  providerLabel: "Never Seen",
  model: "ns-1",
  accountId: "acc-ns",
};

const view = (answeredBy: BotAnsweredBy, bindingId: string | null = null): BotAnswerView => ({
  bindingId,
  bindingGeneration: 3,
  answeredBy,
});

const change = (patch: Partial<BotAnswerChange> = {}): BotAnswerChange => ({
  botId: "bot-a",
  displayName: "리뷰 봇",
  before: CODEX,
  after: UNSEEN,
  blocked: null,
  ...patch,
});

async function openPanel(
  client: ReturnType<typeof createMockClient>,
  props: Partial<Parameters<typeof BotRoutingPanel>[0]> = {},
) {
  const onAnswerChanged = vi.fn();
  renderWithClient(
    <BotRoutingPanel
      botId="bot-a"
      answer={view(CODEX)}
      onAnswerChanged={onAnswerChanged}
      {...props}
    />,
    client,
  );
  const panel = screen.getByTestId("bot-routing-panel");
  fireEvent.click(within(panel).getByText("프로바이더 바인딩과 라우트 단계"));
  await within(panel).findByTestId("bot-bindings-list");
  return { panel, onAnswerChanged };
}

beforeEach(() => {
  localStorage.clear();
  act(() => useLocaleStore.getState().setLanguage("ko"));
});

afterEach(cleanup);

describe("who answers for a bot", () => {
  it.each([
    [
      view({ ...CODEX, source: "bot_model", model: "gpt-6.2" }),
      "Codex · gpt-6.2",
      "이 봇에 고른 모델입니다. 바인딩보다 먼저 씁니다.",
    ],
    [
      view(UNSEEN, "shared-1"),
      "Never Seen · ns-1 · 계정 acc-ns",
      "이 봇이 쓰는 바인딩(shared-1)의 모델입니다.",
    ],
    [view(CODEX), "Codex · 기본 모델", "봇 모델도 바인딩도 고르지 않아 기본값으로 답합니다."],
  ])("names the model and why it answers (%#)", async (answer, model, reason) => {
    const { panel } = await openPanel(createMockClient(), { answer });
    const now = within(panel).getByTestId("bot-answer-now");
    expect(within(now).getByText(model)).toBeTruthy();
    expect(within(now).getByText(reason)).toBeTruthy();
  });

  it("shows why the attached binding cannot answer", async () => {
    const { panel } = await openPanel(createMockClient(), {
      answer: view(
        {
          source: "binding",
          provider: null,
          providerLabel: null,
          model: null,
          accountId: null,
          error: { code: "binding_has_no_chat", message: "server text" },
        },
        "x",
      ),
    });
    const now = within(panel).getByTestId("bot-answer-now");
    expect(within(now).getByText("답할 수 있는 모델 없음")).toBeTruthy();
    expect(within(now).getByRole("alert").textContent).toBe(
      "지금은 답할 수 없습니다. 이 하네스에는 대화에 답하는 기능이 없습니다. 하네스를 바꿔 저장하거나 다른 바인딩을 쓰세요.",
    );
  });

  it("keeps the model on screen and says why it cannot answer right now", async () => {
    const { panel } = await openPanel(createMockClient(), {
      answer: view(
        { ...UNSEEN, error: { code: "account_unavailable", message: "server text" } },
        "shared-1",
      ),
    });
    const now = within(panel).getByTestId("bot-answer-now");
    expect(within(now).getByText("Never Seen · ns-1 · 계정 acc-ns")).toBeTruthy();
    expect(within(now).getByText("이 봇이 쓰는 바인딩(shared-1)의 모델입니다.")).toBeTruthy();
    expect(within(now).getByRole("alert").textContent).toBe(
      "지금은 답할 수 없습니다. 계정이 꺼졌거나 보관됐거나 없습니다. 계정 설정에서 켜거나 다른 바인딩을 쓰세요.",
    );
  });

  it("points a damaged bot model at the binding that replaces it", async () => {
    const { panel } = await openPanel(createMockClient(), {
      answer: view(
        {
          source: "bot_model",
          provider: null,
          providerLabel: null,
          model: null,
          accountId: null,
          error: { code: "bot_model_unreadable", message: "server text" },
        },
        "shared-1",
      ),
    });
    const now = within(panel).getByTestId("bot-answer-now");
    expect(within(now).getByText("답할 수 있는 모델 없음")).toBeTruthy();
    expect(within(now).getByRole("alert").textContent).toBe(
      "지금은 답할 수 없습니다. 저장한 봇 모델 값이 깨져 있습니다. 바인딩에서 ‘이 바인딩으로 답하기’를 누르면 그 값을 지우고 답합니다.",
    );
    expect(within(panel).getAllByTestId("binding-answer-btn").length).toBeGreaterThan(0);
  });

  it("says that route steps do not answer yet", async () => {
    const { panel } = await openPanel(createMockClient());
    expect(within(panel).getByTestId("route-steps-unused").textContent).toBe(
      "아직 답변에 쓰이지 않아요.",
    );
  });

  it("labels a bot with the model that answers, not with a binding its own model overrides", () => {
    const row = {
      botId: "bot-a",
      slug: "bot-a",
      displayName: "리뷰 봇",
      kind: "specialist",
      role: "engineer",
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
      bindingId: "shared-1",
      bindingGeneration: 3,
      answeredBy: { ...CODEX, source: "bot_model", model: "gpt-6.2" },
    };
    const item = mapApiBotToRosterItem(row);
    expect(item.modelLabel).toBe("gpt-6.2");
    expect(item.answer).toEqual(view(row.answeredBy as BotAnsweredBy, "shared-1"));
    const merged = mergeBotDetailIntoRosterItem(item, {
      bot: { ...row, bindingGeneration: 4, answeredBy: UNSEEN },
      providerBinding: { harness: "codex", model: "other" },
    });
    expect(merged.modelLabel).toBe("ns-1");
    expect(merged.answer?.bindingGeneration).toBe(4);
  });
});

describe("answering with a binding", () => {
  it("asks first, names the change, and attaches only after the owner confirms", async () => {
    const client = createMockClient();
    const preview = vi.spyOn(client, "previewBotBinding").mockResolvedValue([change()]);
    const attach = vi.spyOn(client, "switchBotBinding");
    const { panel, onAnswerChanged } = await openPanel(client, {
      answer: view({ ...CODEX, source: "bot_model" }),
    });
    const body = {
      bindingId: "default-claude",
      expectedBindingGeneration: 3,
      clearBotModel: true,
    };

    fireEvent.click(within(panel).getByTestId("binding-answer-btn"));
    let dialog = await screen.findByTestId("bot-answer-confirm-dialog");
    expect(preview).toHaveBeenCalledWith("bot-a", body);
    expect(within(dialog).getByTestId("bot-answer-change").textContent).toContain(
      "Codex · 기본 모델 → Never Seen · ns-1 · 계정 acc-ns",
    );
    expect(dialog.textContent).toContain("이 봇에 고른 모델은 지워집니다.");
    expect(dialog.textContent).toContain("대기 중인 승인 요청은 무효가 됩니다.");
    fireEvent.click(within(dialog).getByTestId("bot-answer-cancel"));
    await waitFor(() => expect(screen.queryByTestId("bot-answer-confirm-dialog")).toBeNull());
    expect(attach).not.toHaveBeenCalled();

    fireEvent.click(within(panel).getByTestId("binding-answer-btn"));
    dialog = await screen.findByTestId("bot-answer-confirm-dialog");
    fireEvent.click(within(dialog).getByTestId("bot-answer-confirm"));
    await within(panel).findByTestId("binding-answer-notice");
    expect(attach).toHaveBeenCalledExactlyOnceWith("bot-a", body);
    expect(onAnswerChanged).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("bot-answer-confirm-dialog")).toBeNull();
  });

  it.each([
    [
      { code: "read_only_unsupported", message: "server text" },
      "읽기 전용으로 실행하지 못하는 프로바이더입니다. 다른 프로바이더를 고르세요.",
    ],
    [
      { code: "seen_first_today", message: "server text" },
      "서버가 이 모델로 답할 수 없다고 알렸습니다(코드: seen_first_today).",
    ],
  ])("warns before saving when the bot could not answer afterwards (%#)", async (blocked, text) => {
    const client = createMockClient();
    vi.spyOn(client, "previewBotBinding").mockResolvedValue([change({ blocked })]);
    const { panel } = await openPanel(client);
    fireEvent.click(within(panel).getByTestId("binding-answer-btn"));
    const dialog = await screen.findByTestId("bot-answer-confirm-dialog");
    expect(within(dialog).getByTestId("bot-answer-change").textContent).toContain(
      `바꾸면 이 봇은 답할 수 없습니다. ${text}`,
    );
    expect(within(dialog).getByTestId("bot-answer-confirm").textContent).toBe("그래도 바꾸기");
    expect(dialog.textContent).not.toContain("이 봇에 고른 모델은 지워집니다.");
  });

  it.each([
    [
      "ko",
      "binding_has_no_chat",
      "이 하네스에는 대화에 답하는 기능이 없습니다. 하네스를 바꿔 저장하거나 다른 바인딩을 쓰세요.",
    ],
    [
      "ko",
      "binding_key_needs_account",
      "보관함 키만으로는 대화에 답할 수 없습니다. 인증 방식을 바꿔 저장하세요. host_cli_login은 서버 컴퓨터의 CLI 로그인을 씁니다.",
    ],
    [
      "ko",
      "binding_account_mismatch",
      "바인딩에 다른 프로바이더의 계정이 붙어 있습니다. 새 바인딩 ID로 저장하거나 다른 바인딩을 쓰세요.",
    ],
    [
      "en",
      "binding_has_no_chat",
      "This harness cannot answer in chat. Save the binding with another harness or use another binding.",
    ],
    [
      "en",
      "binding_key_needs_account",
      "A vault key alone cannot answer in chat. Save the binding with another auth mode. host_cli_login uses the CLI login on the server computer.",
    ],
    [
      "en",
      "binding_account_mismatch",
      "The binding uses another provider's account. Save it under a new binding ID or use another binding.",
    ],
  ] as const)(
    "shows why a binding is refused and attaches nothing (%s %s)",
    async (language, code, reason) => {
      const client = createMockClient();
      vi.spyOn(client, "previewBotBinding").mockRejectedValue(
        new ApiRequestError(409, code, "서버 문장"),
      );
      const attach = vi.spyOn(client, "switchBotBinding");
      const { panel } = await openPanel(client);
      act(() => useLocaleStore.getState().setLanguage(language));
      fireEvent.click(within(panel).getByTestId("binding-answer-btn"));
      expect((await within(panel).findByTestId("binding-answer-error")).textContent).toBe(reason);
      expect(screen.queryByTestId("bot-answer-confirm-dialog")).toBeNull();
      expect(attach).not.toHaveBeenCalled();
    },
  );

  it.each([
    ["ko", "서버가 이 바인딩을 받지 않았습니다. 처음 보는 까닭입니다."],
    ["en", "The server refused this binding. 처음 보는 까닭입니다."],
  ] as const)(
    "shows the server's own words for a refusal it does not know (%s)",
    async (language, text) => {
      const client = createMockClient();
      const refusal = new ApiRequestError(409, "seen_first_today", "처음 보는 까닭입니다.");
      vi.spyOn(client, "previewBotBinding").mockRejectedValue(refusal);
      vi.spyOn(client, "previewProviderBinding").mockRejectedValue(refusal);
      const save = vi.spyOn(client, "upsertProviderBinding");
      const { panel } = await openPanel(client);
      act(() => useLocaleStore.getState().setLanguage(language));
      fireEvent.click(within(panel).getByTestId("binding-answer-btn"));
      expect((await within(panel).findByTestId("binding-answer-error")).textContent).toBe(text);

      fireEvent.click(within(panel).getByText("default-claude"));
      fireEvent.click(within(panel).getByTestId("binding-save-btn"));
      expect((await within(panel).findByTestId("binding-form-error")).textContent).toBe(text);
      expect(save).not.toHaveBeenCalled();
    },
  );

  it("reloads the bot when it was changed somewhere else first", async () => {
    const client = createMockClient();
    vi.spyOn(client, "previewBotBinding").mockRejectedValue(
      new ApiRequestError(409, "binding_generation_conflict", "Expected 3, actual 4"),
    );
    const { panel, onAnswerChanged } = await openPanel(client);
    fireEvent.click(within(panel).getByTestId("binding-answer-btn"));
    expect((await within(panel).findByTestId("binding-answer-error")).textContent).toContain(
      "다른 곳에서 먼저 바꿨습니다.",
    );
    expect(onAnswerChanged).toHaveBeenCalledTimes(1);
  });

  it("marks the binding in use and locks the choice while changes are locked", async () => {
    const inUse = await openPanel(createMockClient(), { answer: view(UNSEEN, "default-claude") });
    expect(within(inUse.panel).getByTestId("binding-in-use").textContent).toBe("사용 중");
    expect(within(inUse.panel).queryByTestId("binding-answer-btn")).toBeNull();
    cleanup();

    const locked = await openPanel(createMockClient(), { estopActive: true });
    expect(
      (within(locked.panel).getByTestId("binding-answer-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });
});

describe("saving a binding other bots use", () => {
  it("names every bot whose model changes and saves only after the owner confirms", async () => {
    const client = createMockClient();
    const preview = vi
      .spyOn(client, "previewProviderBinding")
      .mockResolvedValue([change(), change({ botId: "bot-b", displayName: "문서 봇" })]);
    const save = vi.spyOn(client, "upsertProviderBinding");
    const { panel, onAnswerChanged } = await openPanel(client);
    fireEvent.click(within(panel).getByText("default-claude"));
    fireEvent.change(within(panel).getByTestId("binding-model-input"), {
      target: { value: "next-model" },
    });

    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    let dialog = await screen.findByTestId("bot-answer-confirm-dialog");
    expect(preview.mock.calls[0]?.[0]).toBe("default-claude");
    expect(preview.mock.calls[0]?.[1].model).toBe("next-model");
    expect(dialog.textContent).toContain("봇 2개의 답하는 모델이 바뀝니다.");
    expect(within(dialog).getAllByTestId("bot-answer-change")).toHaveLength(2);
    fireEvent.click(within(dialog).getByTestId("bot-answer-cancel"));
    await waitFor(() => expect(screen.queryByTestId("bot-answer-confirm-dialog")).toBeNull());
    expect(save).not.toHaveBeenCalled();

    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    dialog = await screen.findByTestId("bot-answer-confirm-dialog");
    fireEvent.click(within(dialog).getByTestId("bot-answer-confirm"));
    await within(panel).findByTestId("binding-form-notice");
    expect(save).toHaveBeenCalledTimes(1);
    expect(save.mock.calls[0]).toEqual(preview.mock.calls[0]);
    expect(onAnswerChanged).toHaveBeenCalledTimes(1);
  });

  it("saves without asking when no answer changes, and shows the reason of a refusal", async () => {
    const client = createMockClient();
    const save = vi.spyOn(client, "upsertProviderBinding");
    const { panel } = await openPanel(client);
    fireEvent.click(within(panel).getByText("default-claude"));
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    await within(panel).findByTestId("binding-form-notice");
    expect(save).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("bot-answer-confirm-dialog")).toBeNull();

    vi.spyOn(client, "previewProviderBinding").mockRejectedValue(
      new ApiRequestError(409, "binding_has_no_chat", "server text"),
    );
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    expect((await within(panel).findByTestId("binding-form-error")).textContent).toBe(
      "이 하네스에는 대화에 답하는 기능이 없습니다. 하네스를 바꿔 저장하거나 다른 바인딩을 쓰세요.",
    );
    expect(save).toHaveBeenCalledTimes(1);
  });

  it("says why a limited device cannot preview or save a binding other projects use", async () => {
    const client = createMockClient();
    const refusal = () => new ApiRequestError(403, "project_forbidden", "server text");
    const preview = vi.spyOn(client, "previewProviderBinding").mockRejectedValueOnce(refusal());
    vi.spyOn(client, "upsertProviderBinding").mockRejectedValue(refusal());
    const { panel } = await openPanel(client);
    fireEvent.click(within(panel).getByText("default-claude"));
    const words =
      "다른 프로젝트의 봇도 쓰는 연결이라 이 기기에서는 바꿀 수 없어요. 서버가 있는 컴퓨터에서 바꿔 주세요.";

    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    expect((await within(panel).findByTestId("binding-form-error")).textContent).toBe(words);
    preview.mockResolvedValue([]);
    fireEvent.click(within(panel).getByTestId("binding-save-btn"));
    await waitFor(() => expect(client.upsertProviderBinding).toHaveBeenCalled());
    expect((await within(panel).findByTestId("binding-form-error")).textContent).toBe(words);
  });
});
