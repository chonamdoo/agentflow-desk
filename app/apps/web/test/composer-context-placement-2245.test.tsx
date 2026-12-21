import { type Session, SessionUsage } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Composer, SessionComposer } from "@/components/composer/composer";
import { ComposerContextToolsButton } from "@/components/composer/context-window";
import { RoleChat } from "@/components/orchestration/role-chat";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const CONTEXT_NAME = /컨텍스트|대화 문맥|Context/i;
const ATTACH_NAME = /^(파일 첨부|Attach files)$/;
const INPUT_TOOLS_NAME = /^(입력 도구|Input tools)$/;

const SAMPLE_BOT: BotRosterItem = {
  botId: "bot-context-2245",
  name: "컨텍스트 점검 봇",
  role: "이슈 분석 · 읽기 전용",
  isPrimary: true,
  status: "idle",
  autonomyLevel: 1,
  writeMode: "read_only",
  soulSha256: "b".repeat(64),
  modelLabel: "claude",
  harnessLabel: "default",
  ephemeralSessions: [],
  computerState: "idle",
  memoryNotes: [],
  guards: [],
  capabilities: [],
  routines: [],
  deliverables: [],
  vaultCredentialRefs: [],
  usageSummary: { tokens24h: 0, costUsd24h: 0 },
};

function makeUsage(
  sessionId: string,
  state: "unknown" | "zero" | "observed",
  owner: "user" | "desk" = "user",
) {
  const isUnknown = state === "unknown";
  const usedTokens = isUnknown ? null : state === "zero" ? 0 : 120_000;
  const usedPercent = isUnknown ? null : state === "zero" ? 0 : 60;
  const remainingTokens = isUnknown ? null : 200_000 - (usedTokens ?? 0);
  return SessionUsage.parse({
    sessionId,
    totals: {
      inputTokens: usedTokens ?? 0,
      outputTokens: state === "observed" ? 4_000 : 0,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      totalTokens: state === "observed" ? 124_000 : 0,
      costUsd: state === "observed" ? 0.36 : 0,
      resolvedCostUsd: state === "observed" ? 0.36 : state === "zero" ? 0 : null,
      costStatus: isUnknown ? "no_data" : "reported",
      usageStatus: isUnknown ? "no_data" : "observed",
      estimatedCostUsd: 0,
      unpricedTurns: 0,
      turns: isUnknown ? 0 : 1,
      sessions: isUnknown ? 0 : 1,
      cacheHitRate: null,
    },
    turns: isUnknown ? 0 : 1,
    contextUsage: {
      model: "claude-sonnet-4-6",
      usageStatus: isUnknown ? "unknown" : "observed",
      usedTokens,
      remainingTokens,
      contextWindowTokens: 200_000,
      usedPercent,
      compaction:
        owner === "desk"
          ? {
              owner: "desk",
              source: "desk_bot_window",
              inheritedFrom: null,
              thresholdPercent: null,
              thresholdTokens: null,
              wouldTrigger: null,
              recentMessagesWindow: 20,
              scope: "conversation",
              deskCompactCount: 0,
              providerCompactCount: 1,
              autoCompactCount: 1,
              manualCompactCount: 0,
              totalCompactCount: 1,
              countStatus: "exact",
            }
          : {
              owner: "user",
              source: "user_setting",
              inheritedFrom: "global",
              thresholdPercent: 50,
              thresholdTokens: 100_000,
              wouldTrigger: state === "observed",
              autoCompactCount: 0,
              manualCompactCount: 0,
              totalCompactCount: 0,
            },
    },
  });
}

function assertNoStandaloneToolbarControlBetweenModelAndMic(container: HTMLElement) {
  const tools = container.querySelector(".message-tools");
  expect(tools).toBeTruthy();
  expect(tools?.querySelector('[data-composer-picker="context"]')).toBeNull();
  const buttons = Array.from(tools?.querySelectorAll("button") ?? []);
  const modelIndex = buttons.findIndex(
    (btn) => btn.getAttribute("data-composer-picker") === "model",
  );
  const micIndex = buttons.findIndex((btn) => btn.closest(".message-voice") !== null);
  expect(modelIndex).toBeGreaterThanOrEqual(0);
  expect(micIndex).toBeGreaterThan(modelIndex);
  expect(buttons.slice(modelIndex + 1, micIndex)).toHaveLength(0);
}

async function openPlusContextDialogInDom(container: HTMLElement): Promise<{
  trigger: HTMLButtonElement;
  dialog: HTMLElement;
  attachDisabled: boolean;
}> {
  const plusTrigger = await waitFor(() => {
    const tools = container.querySelector(".message-tools");
    const candidate = tools?.querySelector("button.message-attach") as HTMLButtonElement | null;
    expect(candidate).toBeTruthy();
    expect(candidate?.isConnected).toBe(true);
    expect(candidate?.disabled).toBe(false);
    expect(candidate?.getAttribute("aria-label")).toMatch(INPUT_TOOLS_NAME);
    expect(candidate?.getAttribute("aria-haspopup")).toBe("menu");
    expect(candidate?.getAttribute("aria-expanded")).toBe("false");
    if (!candidate) throw new Error("Missing + Input tools trigger");
    return candidate;
  });

  expect(plusTrigger.disabled).toBe(false);
  plusTrigger.focus();
  fireEvent.keyDown(plusTrigger, { key: "Enter" });
  const menu = (await screen.findByRole("menu")) as HTMLElement;
  const attachItem = within(menu).getByRole("menuitem", { name: ATTACH_NAME });
  const attachDisabled =
    attachItem.getAttribute("aria-disabled") === "true" || attachItem.hasAttribute("data-disabled");
  const contextItem = menu.querySelector('[data-composer-picker="context"]') as HTMLElement | null;
  expect(contextItem).toBeTruthy();
  expect(contextItem?.getAttribute("role")).toBe("menuitem");
  if (!contextItem) throw new Error("Missing context menu item");

  fireEvent.click(contextItem);
  const dialog = (await screen.findByRole("dialog", { name: CONTEXT_NAME })) as HTMLElement;
  await within(dialog).findByTestId("context-window-reading");
  return { trigger: plusTrigger, dialog, attachDisabled };
}

async function openModelMenuContextInDom(container: HTMLElement): Promise<{
  trigger: HTMLButtonElement;
  modelPicker: HTMLElement;
}> {
  const tools = container.querySelector(".message-tools");
  const modelTrigger = tools?.querySelector(
    'button[data-composer-picker="model"]',
  ) as HTMLButtonElement | null;
  expect(modelTrigger).toBeTruthy();
  if (!modelTrigger) throw new Error("Missing model picker trigger");

  fireEvent.click(modelTrigger);
  const modelPicker = await screen.findByTestId("model-picker");
  expect(modelPicker.querySelector('[data-composer-picker="context"]')).toBeNull();
  await within(modelPicker).findByTestId("context-window-reading");
  return { trigger: modelTrigger, modelPicker };
}

afterEach(() => {
  useConnectionStore.setState({ viewOnly: false });
  vi.restoreAllMocks();
});

describe("composer context placement (#2245)", () => {
  it("routes ordinary noncompact Desk sessions through + Input tools menu to dialog without duplicating context in model picker and restores focus on Escape", async () => {
    const client = createMockClient();
    const session: Session = makeSession({
      id: "s-context-2245",
      projectId: "p-storefront",
      role: "agent",
      status: "idle",
      provider: "claude",
      model: "claude-sonnet-4-6",
      purpose: "Check regular session composer context",
      workKey: "issue:2245",
    });
    const usageSpy = vi
      .spyOn(mockUsageApi, "session")
      .mockResolvedValue(makeUsage(session.id, "observed"));

    const view = renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    await waitFor(() => {
      const model = view.container.querySelector(
        '.message-tools button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(model).toBeTruthy();
      expect(model?.disabled).toBe(false);
    });
    await waitFor(() => expect(usageSpy).toHaveBeenCalledTimes(1));

    assertNoStandaloneToolbarControlBetweenModelAndMic(view.container);
    const plusTrigger = view.container.querySelector(
      ".message-tools button.message-attach",
    ) as HTMLButtonElement | null;
    expect(plusTrigger).toBeTruthy();
    expect(plusTrigger?.getAttribute("aria-label")).toMatch(INPUT_TOOLS_NAME);
    expect(plusTrigger?.getAttribute("aria-haspopup")).toBe("menu");
    expect(plusTrigger?.getAttribute("aria-expanded")).toBe("false");

    const callsBeforePlus = usageSpy.mock.calls.length;
    plusTrigger?.focus();
    fireEvent.keyDown(plusTrigger as HTMLButtonElement, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByRole("menuitem", { name: ATTACH_NAME })).toBeTruthy();
    expect(menu.querySelector('[data-composer-picker="context"]')).toBeTruthy();
    expect(usageSpy).toHaveBeenCalledTimes(callsBeforePlus);

    const contextItem = menu.querySelector('[data-composer-picker="context"]') as HTMLElement;
    fireEvent.click(contextItem);
    const dialog = await screen.findByRole("dialog", { name: CONTEXT_NAME });
    const reading = await within(dialog).findByTestId("context-window-reading");
    await waitFor(() => {
      expect(reading.getAttribute("data-usage-status")).toBe("observed");
      expect(reading.textContent).toContain("60%");
    });
    expect(usageSpy.mock.calls.length - callsBeforePlus).toBeLessThanOrEqual(1);
    expect(within(dialog).getByTestId("context-compaction-policy")).toBeTruthy();
    expect(within(dialog).getByTestId("session-compaction-controls")).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: CONTEXT_NAME })).toBeNull();
      expect(document.activeElement).toBe(plusTrigger);
    });

    const modelTrigger = view.container.querySelector(
      '.message-tools button[data-composer-picker="model"]',
    ) as HTMLButtonElement;
    fireEvent.click(modelTrigger);
    const modelPicker = await screen.findByTestId("model-picker");
    expect(within(modelPicker).queryByTestId("context-window-reading")).toBeNull();
    expect(modelPicker.querySelector('[data-composer-picker="context"]')).toBeNull();
    fireEvent.keyDown(modelPicker, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("model-picker")).toBeNull();
      expect(document.activeElement).toBe(modelTrigger);
    });
  });

  it("keeps compact Desk sessions on direct + attach without a context menu", async () => {
    const client = createMockClient();
    const session: Session = makeSession({
      id: "s-compact-2245",
      projectId: "p-storefront",
      role: "agent",
      status: "idle",
      provider: "claude",
      model: "claude-sonnet-4-6",
      purpose: "Compact side chat",
      workKey: "issue:2245",
    });

    const view = renderWithClient(
      <SessionComposer session={session} running={false} compact />,
      client,
      { withRouter: true },
    );
    const tools = await waitFor(() => {
      const candidate = view.container.querySelector(".message-tools");
      expect(candidate).toBeTruthy();
      return candidate as HTMLElement;
    });
    expect(tools.querySelector('[data-composer-picker="context"]')).toBeNull();
    const plusTrigger = tools.querySelector("button.message-attach") as HTMLButtonElement | null;
    expect(plusTrigger).toBeTruthy();
    expect(plusTrigger?.getAttribute("aria-label")).toMatch(ATTACH_NAME);
    expect(plusTrigger?.hasAttribute("aria-haspopup")).toBe(false);
    expect(plusTrigger?.hasAttribute("aria-expanded")).toBe(false);
    expect(screen.queryByTestId("context-window-reading")).toBeNull();
  });

  it("does not render an empty context row in a draft composer without context", async () => {
    const view = renderWithClient(
      <Composer
        draftKey="draft-no-context-2245"
        source={{ kind: "project", projectId: "p-storefront", provider: null }}
        placeholder="Message"
        options={null}
        running={false}
        sending={false}
        onSend={vi.fn()}
      />,
      createMockClient(),
      { withRouter: true },
    );
    const tools = await waitFor(() => {
      const candidate = view.container.querySelector(".message-tools");
      expect(candidate).toBeTruthy();
      return candidate as HTMLElement;
    });
    expect(tools.querySelector('[data-composer-picker="context"]')).toBeNull();
    const plusTrigger = tools.querySelector("button.message-attach") as HTMLButtonElement | null;
    expect(plusTrigger).toBeTruthy();
    expect(plusTrigger?.getAttribute("aria-label")).toMatch(ATTACH_NAME);
    expect(plusTrigger?.hasAttribute("aria-haspopup")).toBe(false);
    expect(plusTrigger?.hasAttribute("aria-expanded")).toBe(false);
    expect(screen.queryByTestId("context-window-reading")).toBeNull();
  });

  it("preserves orchestrator and PM role chat context inside the model menu footer with direct + attach and restores focus to model trigger on Escape", async () => {
    const orchestratorView = renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      createMockClient(),
      { withRouter: true },
    );
    await waitFor(() => {
      const model = orchestratorView.container.querySelector(
        '.message-tools button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(model).toBeTruthy();
      expect(model?.disabled).toBe(false);
    });

    assertNoStandaloneToolbarControlBetweenModelAndMic(orchestratorView.container);
    const orchPlus = orchestratorView.container.querySelector(
      ".message-tools button.message-attach",
    ) as HTMLButtonElement | null;
    expect(orchPlus?.getAttribute("aria-label")).toMatch(ATTACH_NAME);
    expect(orchPlus?.hasAttribute("aria-haspopup")).toBe(false);
    expect(orchPlus?.hasAttribute("aria-expanded")).toBe(false);
    const orchOpened = await openModelMenuContextInDom(orchestratorView.container);
    expect(within(orchOpened.modelPicker).getByTestId("context-window-reading")).toBeTruthy();
    fireEvent.keyDown(orchOpened.modelPicker, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("model-picker")).toBeNull();
      expect(document.activeElement).toBe(orchOpened.trigger);
    });
    orchestratorView.unmount();

    const pmSession: Session = makeSession({
      id: "s-pm-2245",
      projectId: "p-storefront",
      role: "pm",
      status: "idle",
      provider: "claude",
      model: "claude-sonnet-4-6",
      purpose: "PM role session",
      workKey: "pm:p-storefront",
    });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(makeUsage(pmSession.id, "observed"));
    const pmView = renderWithClient(
      <SessionComposer session={pmSession} running={false} />,
      createMockClient(),
      { withRouter: true },
    );
    await waitFor(() => {
      const model = pmView.container.querySelector(
        '.message-tools button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(model).toBeTruthy();
      expect(model?.disabled).toBe(false);
    });
    assertNoStandaloneToolbarControlBetweenModelAndMic(pmView.container);
    const pmPlus = pmView.container.querySelector(
      ".message-tools button.message-attach",
    ) as HTMLButtonElement | null;
    expect(pmPlus?.getAttribute("aria-label")).toMatch(ATTACH_NAME);
    expect(pmPlus?.hasAttribute("aria-haspopup")).toBe(false);
    expect(pmPlus?.hasAttribute("aria-expanded")).toBe(false);
    const pmOpened = await openModelMenuContextInDom(pmView.container);
    expect(within(pmOpened.modelPicker).getByTestId("context-window-reading")).toBeTruthy();
    fireEvent.keyDown(pmOpened.modelPicker, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("model-picker")).toBeNull();
      expect(document.activeElement).toBe(pmOpened.trigger);
    });
  });

  it("moves bot composer standalone context into + Input tools menu without refetching on +, refetches at most once on context select, and restores focus on Escape", async () => {
    const usageSpy = vi
      .spyOn(mockUsageApi, "session")
      .mockResolvedValue(makeUsage(`bot:${SAMPLE_BOT.botId}`, "observed", "desk"));

    const view = renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId={SAMPLE_BOT.botId}
        onSelectBot={() => {}}
        selectedRoomId={null}
        onSelectRoom={() => {}}
      />,
      createMockClient(),
      { withRouter: true },
    );

    const form = await screen.findByTestId("bot-run-form");
    await waitFor(() => {
      const plusTrigger = form.querySelector(
        ".message-tools button.message-attach",
      ) as HTMLButtonElement | null;
      expect(plusTrigger).toBeTruthy();
      expect(plusTrigger?.disabled).toBe(false);
      expect(plusTrigger?.getAttribute("aria-haspopup")).toBe("menu");
    });
    await waitFor(() => expect(usageSpy).toHaveBeenCalledTimes(1));
    expect(form.querySelector('.message-tools [data-composer-picker="context"]')).toBeNull();

    const callsBeforePlus = usageSpy.mock.calls.length;
    const plusTrigger = form.querySelector(
      ".message-tools button.message-attach",
    ) as HTMLButtonElement;
    plusTrigger.focus();
    fireEvent.keyDown(plusTrigger, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByRole("menuitem", { name: ATTACH_NAME })).toBeTruthy();
    expect(menu.querySelector('[data-composer-picker="context"]')).toBeTruthy();
    expect(usageSpy).toHaveBeenCalledTimes(callsBeforePlus);

    fireEvent.click(menu.querySelector('[data-composer-picker="context"]') as HTMLElement);
    const dialog = await screen.findByRole("dialog", { name: CONTEXT_NAME });
    const reading = await within(dialog).findByTestId("context-window-reading");
    expect(reading.getAttribute("data-usage-status")).toBe("observed");
    expect(within(dialog).getByTestId("context-compaction-source")).toBeTruthy();
    expect(within(dialog).getByTestId("context-compaction-policy")).toBeTruthy();
    expect(usageSpy.mock.calls.length - callsBeforePlus).toBeLessThanOrEqual(1);

    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: CONTEXT_NAME })).toBeNull();
      expect(document.activeElement).toBe(plusTrigger);
    });
    view.unmount();
  });

  it.each(["bot:no-reading", "room:no-reading"] as const)(
    "keeps %s + trigger as a stable Input tools menu with only attachment and no empty entries before and without context reading",
    async (sessionId) => {
      const onAttach = vi.fn();
      let resolveUsage!: (value: SessionUsage) => void;
      const pending = new Promise<SessionUsage>((resolve) => {
        resolveUsage = resolve;
      });
      vi.spyOn(mockUsageApi, "session").mockReturnValue(pending);

      const view = renderWithClient(
        <ComposerContextToolsButton
          source={{ usageSessionId: sessionId, refreshKey: "empty" }}
          onAttach={onAttach}
        />,
      );

      const trigger = await screen.findByRole("button", { name: INPUT_TOOLS_NAME });
      expect(trigger.getAttribute("aria-haspopup")).toBe("menu");
      expect(trigger.getAttribute("aria-expanded")).toBe("false");

      trigger.focus();
      fireEvent.keyDown(trigger, { key: "Enter" });
      const pendingMenu = await screen.findByRole("menu");
      const pendingItems = within(pendingMenu).getAllByRole("menuitem");
      expect(pendingItems).toHaveLength(1);
      expect(pendingItems[0]?.textContent).toMatch(ATTACH_NAME);
      expect(pendingMenu.querySelector('[data-composer-picker="context"]')).toBeNull();
      expect(pendingMenu.querySelector('[role="separator"]')).toBeNull();
      fireEvent.keyDown(pendingMenu, { key: "Escape" });
      await waitFor(() => {
        expect(screen.queryByRole("menu")).toBeNull();
        expect(document.activeElement).toBe(trigger);
      });

      resolveUsage({
        ...makeUsage(sessionId, "unknown", "desk"),
        contextUsage: undefined,
      });
      await waitFor(() => expect(trigger.getAttribute("aria-haspopup")).toBe("menu"));

      fireEvent.keyDown(trigger, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      const items = within(menu).getAllByRole("menuitem");
      expect(items).toHaveLength(1);
      expect(items[0]?.textContent).toMatch(ATTACH_NAME);
      expect(menu.querySelector('[data-composer-picker="context"]')).toBeNull();
      expect(menu.querySelector('[role="separator"]')).toBeNull();

      fireEvent.click(items[0] as HTMLElement);
      expect(onAttach).toHaveBeenCalledTimes(1);
      view.unmount();
    },
  );

  it("keeps view-only attachment menu item and file input disabled while keeping context reading accessible", async () => {
    useConnectionStore.setState({ viewOnly: true });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      makeUsage(`bot:${SAMPLE_BOT.botId}`, "observed", "desk"),
    );

    const view = renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId={SAMPLE_BOT.botId}
        onSelectBot={() => {}}
        selectedRoomId={null}
        onSelectRoom={() => {}}
      />,
      createMockClient(),
      { withRouter: true },
    );

    const form = await screen.findByTestId("bot-run-form");
    const fileInput = screen.getByTestId("bot-attach-input") as HTMLInputElement;
    expect(fileInput.disabled).toBe(true);

    const opened = await openPlusContextDialogInDom(form);
    expect(opened.trigger.disabled).toBe(false);
    expect(opened.attachDisabled).toBe(true);
    const reading = await within(opened.dialog).findByTestId("context-window-reading");
    expect(reading.getAttribute("data-usage-status")).toBe("observed");
    expect(reading.textContent).toContain("60%");

    fireEvent.keyDown(opened.dialog, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: CONTEXT_NAME })).toBeNull();
      expect(document.activeElement).toBe(opened.trigger);
    });
    view.unmount();
  });
});
