import { type Session, SessionUsage } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Composer, SessionComposer } from "@/components/composer/composer";
import { RoleChat } from "@/components/orchestration/role-chat";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { renderWithClient } from "./utils";

const CONTEXT_NAME = /컨텍스트|대화 문맥|Context/i;
const ATTACH_NAME = /^(파일 첨부|Attach files)$/;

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

async function openComposerContextInDom(container: HTMLElement): Promise<{
  source: "plus_extras" | "model_menu";
  surface: HTMLElement;
  hasAttachAction: boolean;
}> {
  const tools = container.querySelector(".message-tools");
  const plusTrigger = tools?.querySelector("button.message-attach") as HTMLButtonElement | null;
  if (
    plusTrigger &&
    (plusTrigger.hasAttribute("aria-haspopup") || plusTrigger.hasAttribute("aria-expanded"))
  ) {
    if (plusTrigger.getAttribute("aria-haspopup") === "menu") {
      fireEvent.keyDown(plusTrigger, { key: "Enter" });
    } else {
      fireEvent.click(plusTrigger);
    }
    const surface = await waitFor(() => {
      const candidate =
        document.querySelector('[role="menu"]') ?? document.querySelector('[role="dialog"]');
      if (!candidate) throw new Error("menu not opened");
      return candidate as HTMLElement;
    });
    const hasAttachAction =
      within(surface).queryByRole("menuitem", { name: ATTACH_NAME }) !== null ||
      within(surface).queryByRole("button", { name: ATTACH_NAME }) !== null;
    if (within(surface).queryByTestId("context-window-reading")) {
      return { source: "plus_extras", surface, hasAttachAction };
    }
    const contextItem = Array.from(surface.querySelectorAll('[role="menuitem"], button')).find(
      (node) => CONTEXT_NAME.test(node.textContent ?? ""),
    );
    if (contextItem) {
      fireEvent.click(contextItem);
      const reading = await screen.findByTestId("context-window-reading");
      const dialog =
        (reading.closest('[role="dialog"], [role="menu"]') as HTMLElement | null) ?? document.body;
      return { source: "plus_extras", surface: dialog, hasAttachAction };
    }
    fireEvent.keyDown(surface, { key: "Escape" });
  }

  const modelTrigger = tools?.querySelector(
    'button[data-composer-picker="model"]',
  ) as HTMLButtonElement | null;
  if (modelTrigger) {
    fireEvent.click(modelTrigger);
    const modelPicker = await screen.findByTestId("model-picker");
    if (within(modelPicker).queryByTestId("context-window-reading")) {
      return { source: "model_menu", surface: modelPicker, hasAttachAction: false };
    }
    fireEvent.keyDown(modelPicker, { key: "Escape" });
  }

  throw new Error(
    "Context usage entry point was not found in composer + extras menu or model menu",
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("composer context placement (#2245)", () => {
  it("removes standalone context between model and mic on regular sessions while keeping usage and compaction settings in the model menu footer and preserving direct + attach", async () => {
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
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(makeUsage(session.id, "observed"));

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

    assertNoStandaloneToolbarControlBetweenModelAndMic(view.container);
    const plusTrigger = view.container.querySelector(
      ".message-tools button.message-attach",
    ) as HTMLButtonElement | null;
    expect(plusTrigger).toBeTruthy();
    expect(plusTrigger?.getAttribute("aria-label")).toMatch(ATTACH_NAME);
    expect(plusTrigger?.hasAttribute("aria-haspopup")).toBe(false);
    expect(plusTrigger?.hasAttribute("aria-expanded")).toBe(false);
    const opened = await openComposerContextInDom(view.container);
    expect(opened.source).toBe("model_menu");
    const reading = await within(opened.surface).findByTestId("context-window-reading");
    await waitFor(() => {
      expect(reading.getAttribute("data-usage-status")).toBe("observed");
      expect(reading.textContent).toContain("60%");
    });
    expect(within(opened.surface).getByTestId("context-compaction-policy")).toBeTruthy();
    expect(within(opened.surface).getByTestId("session-compaction-controls")).toBeTruthy();
    fireEvent.keyDown(opened.surface, { key: "Escape" });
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

  it("preserves role chat context inside the model menu without adding a standalone toolbar control", async () => {
    const view = renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      createMockClient(),
      { withRouter: true },
    );
    await waitFor(() => {
      const model = view.container.querySelector(
        '.message-tools button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(model).toBeTruthy();
      expect(model?.disabled).toBe(false);
    });

    assertNoStandaloneToolbarControlBetweenModelAndMic(view.container);
    const opened = await openComposerContextInDom(view.container);
    expect(opened.source).toBe("model_menu");
    expect(within(opened.surface).getByTestId("context-window-reading")).toBeTruthy();
    fireEvent.keyDown(opened.surface, { key: "Escape" });
  });

  it("moves bot composer standalone context out of the toolbar while keeping bot context accessible via + extras", async () => {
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
    await waitFor(() => {
      const plusTrigger = form.querySelector(
        ".message-tools button.message-attach",
      ) as HTMLButtonElement | null;
      expect(plusTrigger).toBeTruthy();
      expect(plusTrigger?.disabled).toBe(false);
      expect(plusTrigger?.getAttribute("aria-haspopup")).toBe("menu");
    });
    expect(form.querySelector('.message-tools [data-composer-picker="context"]')).toBeNull();
    const opened = await openComposerContextInDom(form);
    expect(opened.source).toBe("plus_extras");
    expect(opened.hasAttachAction).toBe(true);
    const reading = await within(opened.surface).findByTestId("context-window-reading");
    expect(reading.getAttribute("data-usage-status")).toBe("observed");
    expect(within(opened.surface).getByTestId("context-compaction-source")).toBeTruthy();
    expect(within(opened.surface).getByTestId("context-compaction-policy")).toBeTruthy();
    view.unmount();
  });
});
