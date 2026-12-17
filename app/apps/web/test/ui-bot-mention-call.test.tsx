import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import {
  applyAtMention,
  BotCallCardList,
  type BotMentionCandidate,
  BotMentionPopup,
  extractAtMentionQuery,
  MentionHighlightedText,
  parseBotCallToolEvents,
} from "@/components/ui/design-system";
import { createMockClient } from "@/lib/api/mock";
import { SettingsPage } from "@/routes/settings";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-research",
    name: "리서치 봇",
    role: "자료 조사와 요약을 담당합니다",
    originTemplateId: "research_watch",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "claude-sonnet-4-6",
    harnessLabel: "claude",
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 1200, costUsd24h: 0.03 },
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("UI SSOT bot mention popup, bot call cards, and workflow navigation", () => {
  it("extracts @ mention queries with Korean/ASCII and rejects emails", () => {
    expect(extractAtMentionQuery("", 0)).toBeNull();
    expect(extractAtMentionQuery("@", 1)).toEqual({ start: 0, end: 1, query: "" });
    expect(extractAtMentionQuery("안녕 @코", 5)).toEqual({ start: 3, end: 5, query: "코" });
    expect(extractAtMentionQuery("user@example.com", 16)).toBeNull();

    const applied = applyAtMention("안녕 @코 확인해줘", { start: 3, end: 5 }, "코딩");
    expect(applied).toEqual({ text: "안녕 @코딩  확인해줘", caret: 7 });
  });

  it("reveals the selected bot without scrolling the page", () => {
    const candidates = Array.from({ length: 8 }, (_, id) => ({
      botId: String(id),
      displayName: String(id),
      slug: String(id),
      role: "연구",
    }));
    const popup = (activeIndex: number) => (
      <BotMentionPopup
        id="mentions"
        candidates={candidates}
        activeIndex={activeIndex}
        onHover={vi.fn()}
        onPick={vi.fn()}
      />
    );
    const resize = new EventTarget();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly notify: () => void) {}
        observe(element: Element) {
          if (element.getAttribute("role") === "listbox")
            resize.addEventListener("resize", this.notify);
        }
        disconnect() {
          resize.removeEventListener("resize", this.notify);
        }
      },
    );
    const { rerender } = render(popup(0));
    const list = screen.getByRole("listbox");
    let height = 88;
    let contentHeight = 352;
    Object.defineProperty(list, "scrollHeight", { get: () => contentHeight });
    Object.defineProperty(list, "clientHeight", { get: () => height });
    vi.spyOn(list, "getBoundingClientRect").mockImplementation(
      () => new DOMRect(0, 50, 160, height),
    );
    const rows = screen.getAllByRole("option");
    for (const [index, row] of rows.entries()) {
      vi.spyOn(row, "getBoundingClientRect").mockImplementation(
        () => new DOMRect(0, 50 + 44 * index - list.scrollTop - (352 - contentHeight), 160, 44),
      );
    }
    rerender(popup(7));
    expect(list.scrollTop).toBe(264);
    height = 176;
    list.scrollTop = 176;
    fireEvent.scroll(list);
    resize.dispatchEvent(new Event("resize"));
    height = 132;
    resize.dispatchEvent(new Event("resize"));
    expect(list.scrollTop).toBe(220);
    contentHeight = 308;
    list.scrollTop = 176;
    fireEvent.scroll(list);
    height = 88;
    resize.dispatchEvent(new Event("resize"));
    expect(list.scrollTop).toBe(220);
    contentHeight = 352;
    resize.dispatchEvent(new Event("resize"));
    expect(list.scrollTop).toBe(264);
    list.scrollTop = 30;
    fireEvent.scroll(list);
    height = 132;
    resize.dispatchEvent(new Event("resize"));
    expect(list.scrollTop).toBe(30);
    rerender(popup(0));
    expect(list.scrollTop).toBe(0);
  });

  it("renders BotMentionPopup and handles hover/click picking", () => {
    const onHover = vi.fn();
    const onPick = vi.fn();
    const candidates: BotMentionCandidate[] = [
      { botId: "b1", displayName: "리서치 봇", slug: "research", role: "자료 조사" },
      { botId: "b2", displayName: "코딩", slug: "coding", role: "코드 작성" },
    ];
    renderWithClient(
      <BotMentionPopup
        id="mention-test"
        candidates={candidates}
        activeIndex={0}
        onHover={onHover}
        onPick={onPick}
      />,
      createMockClient(),
    );

    expect(screen.getByTestId("bot-mention-popup").textContent).toContain("봇");
    expect(screen.getByTestId("bot-mention-popup").textContent).toContain("채팅 >");

    const codingOption = screen.getByTestId("bot-mention-option-b2");
    fireEvent.mouseEnter(codingOption);
    expect(onHover).toHaveBeenCalledWith(1);
    fireEvent.mouseDown(codingOption);
    expect(onPick).toHaveBeenCalledWith(candidates[1]);
  });

  it("parses and renders outgoing, incoming, and reply bot-call cards plus mention pills", () => {
    const items = parseBotCallToolEvents([
      {
        tool: "bot_handoff",
        status: "awaiting_approval",
        summary: JSON.stringify({
          kind: "outgoing",
          mode: "ask",
          peerBotName: "리서치 봇",
          promptPreview: "PR 상태 확인",
        }),
      },
      {
        tool: "bot_handoff",
        status: "allowed",
        summary: JSON.stringify({
          kind: "incoming",
          mode: "delegate",
          peerBotName: "운영 봇",
          promptPreview: "배포 확인 요청",
        }),
      },
      {
        tool: "bot_handoff",
        status: "allowed",
        summary: JSON.stringify({
          kind: "reply",
          mode: "ask",
          peerBotName: "리서치 봇",
          replyPreview: "테스트 통과했습니다",
        }),
      },
    ]);

    expect(items).toHaveLength(3);
    renderWithClient(
      <div>
        <MentionHighlightedText text="@리서치 봇 user@example.com 확인" botNames={["리서치 봇"]} />
        <BotCallCardList items={items} />
      </div>,
      createMockClient(),
    );

    const pills = screen.getAllByTestId("mention-pill");
    expect(pills).toHaveLength(1);
    expect(pills[0]?.textContent).toBe("@리서치 봇");
    expect(screen.getByTestId("bot-call-card-list").textContent).toContain(
      "➤ 질문 대상 리서치 봇 · PR 상태 확인",
    );
    expect(screen.getByTestId("bot-call-card-list").textContent).toContain("운영 봇");
    expect(screen.getByTestId("bot-call-card-list").textContent).toContain(
      "Re: 테스트 통과했습니다",
    );
  });

  it("wires @ mention popup, mention pills, and bot-call cards inside BotWorkspace", () => {
    const bots = [
      makeBot({ botId: "bot-research", name: "리서치 봇" }),
      makeBot({ botId: "bot-coding", name: "코딩", role: "코드 작업", isPrimary: true }),
    ];

    renderWithClient(
      <BotWorkspace
        bots={bots}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botMessages={[
          {
            messageId: "m-user-1",
            conversationId: "conv-1",
            botId: "bot-coding",
            seq: 1,
            role: "user",
            content: "@리서치 봇 자료 요약 부탁해",
            createdAt: 1000,
          },
          {
            messageId: "m-asst-1",
            conversationId: "conv-1",
            botId: "bot-coding",
            seq: 2,
            role: "assistant",
            content: "요청을 전달했습니다.",
            statusCode: "completed",
            toolEvents: [
              {
                tool: "bot_handoff",
                status: "allowed",
                summary: JSON.stringify({
                  kind: "outgoing",
                  mode: "ask",
                  peerBotName: "리서치 봇",
                  promptPreview: "자료 요약",
                }),
              },
            ],
            createdAt: 2000,
          },
        ]}
        onDispatchTicket={() => {}}
      />,
      createMockClient(),
    );

    const userMsg = screen.getByTestId("bot-chat-msg-m-user-1");
    expect(within(userMsg).getByTestId("mention-pill").textContent).toBe("@리서치 봇");

    const asstMsg = screen.getByTestId("bot-chat-msg-m-asst-1");
    expect(within(asstMsg).getByTestId("bot-call-card-list").textContent).toContain(
      "➤ 질문 대상 리서치 봇 · 자료 요약",
    );
    expect(within(asstMsg).queryByTestId("bot-chat-tools-m-asst-1")).toBeNull();

    const input = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "@리서", selectionStart: 3 } });
    fireEvent.select(input, { target: { selectionStart: 3 } });
    expect(screen.getByTestId("bot-mention-popup")).toBeTruthy();

    fireEvent.keyDown(input, { key: "Enter" });
    expect(input.value).toBe("@리서치 봇 ");
  });

  it("places 작업 흐름 in Sidebar primary nav and CodingWorkflowSettingsCard at top of SettingsPage", async () => {
    const client = createMockClient();
    await client.updateSettings({ appearance: { language: "ko" } });
    const previousLanguage = useLocaleStore.getState().language;
    onTestFinished(() => useLocaleStore.getState().setLanguage(previousLanguage));
    useLocaleStore.getState().setLanguage("ko");
    renderWithClient(
      <div>
        <Sidebar width={260} />
        <SettingsPage section="general" />
      </div>,
      client,
      { withRouter: true },
    );

    const sidebarRoot = await screen.findByTestId("sidebar-tree-root");
    expect(sidebarRoot.textContent).toContain("작업 흐름");
    expect(screen.getByTestId("sidebar-workflows")).toBeTruthy();

    const workflowCard = await screen.findByTestId("settings-coding-workflow-card");
    const wrapper = workflowCard.closest("#af-workflow");
    expect(wrapper).toBeTruthy();
    const subtitle = screen.getByTestId("settings-section-subtitle");
    expect(subtitle.previousElementSibling).toBe(screen.getByTestId("settings-section-heading"));
    expect(wrapper?.previousElementSibling).toBe(subtitle);
  });
});
