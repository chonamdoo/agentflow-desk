import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BotRoomSummary, BotRosterItem } from "@/components/bots/bot-workspace";
import { AmbientTopBar } from "@/components/shell/ambient-bar";
import { createMockClient } from "@/lib/api/mock";
import { BotsPage } from "@/routes/bots";
import { renderWithClient } from "./utils";

const INDEX_CSS_PATH = resolve(import.meta.dirname, "../src/index.css");
const TRANSCRIPT_PATH = resolve(import.meta.dirname, "../src/components/thread/transcript.tsx");
const THREAD_VIEW_PATH = resolve(import.meta.dirname, "../src/components/thread/thread-view.tsx");

function mockViewportWidth(width: number) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        matches:
          (query.includes("767.98px") && width < 768) ||
          (query.includes("1023.98px") && width < 1024) ||
          (query.includes("1279.98px") && width < 1280),
        media: query,
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as MediaQueryList,
  );
}

const SAMPLE_BOT: BotRosterItem = {
  botId: "bot-deep-drill",
  name: "딥 드릴",
  role: "이슈 분석 · 읽기 전용",
  isPrimary: true,
  status: "idle",
  autonomyLevel: 1,
  writeMode: "read_only",
  soulSha256: "a".repeat(64),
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

const SAMPLE_ROOM: BotRoomSummary = {
  roomId: "room-release",
  name: "릴리즈 점검",
  memberCount: 2,
  members: [],
  activeChainStatus: "idle",
};

describe("web #1042 visual parity tokens & layout alignment", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("aligns ambient-bar spacing/font-size, statusbar gap, starter flex-start, session 72px textarea, transcript 762px, and mobile composer pill", async () => {
    const css = readFileSync(INDEX_CSS_PATH, "utf8");
    const transcriptSource = readFileSync(TRANSCRIPT_PATH, "utf8");
    const threadViewSource = readFileSync(THREAD_VIEW_PATH, "utf8");

    expect(css).toContain(
      '-apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", "Noto Sans KR", Arial, sans-serif;',
    );
    expect(css).toContain('[data-e810-shell="true"] [data-testid="ambient-footer"].statusbar {');
    expect(css).toContain("gap: 8px;");
    expect(css).toContain(".request-example {\n    justify-content: flex-start;");
    expect(css).toContain(
      '[data-composer-surface="session"] .message-body {\n    min-height: 72px;',
    );
    expect(css).toContain("padding: 8px 14px 12px;");
    expect(css).toContain("border-radius: 24px;");
    expect(css).toContain("min-height: 44px;");

    expect(transcriptSource).toContain("max-w-[762px]");
    expect(transcriptSource).toContain("md:px-px");
    expect(threadViewSource).toContain(
      'data-composer-surface={session.role === "orchestrator" ? "home" : "session"}',
    );

    renderWithClient(<AmbientTopBar enableLiveEstopStatus={false} />, createMockClient(), {
      withRouter: true,
    });
    const bar = await screen.findByTestId("ambient-bar");
    expect(bar.className).toContain("pl-3");
    expect(bar.className).toContain("gap-[5px]");
    expect(bar.className).toContain("text-[15px]");
  });

  it("renders mobile-bots-list without leaking desktop textarea on phone /bots list route, and restores workspace on bot detail or desktop", async () => {
    mockViewportWidth(390);
    const mobileList = renderWithClient(
      <BotsPage initialBots={[SAMPLE_BOT]} initialRooms={[SAMPLE_ROOM]} />,
      createMockClient(),
      { withRouter: true },
    );

    expect(await screen.findByTestId("mobile-bots-list")).toBeTruthy();
    expect(screen.getByTestId(`mobile-bot-row-${SAMPLE_BOT.botId}`)).toBeTruthy();
    expect(screen.getByTestId(`mobile-room-row-${SAMPLE_ROOM.roomId}`)).toBeTruthy();
    expect(screen.queryByTestId("bot-run-prompt-input")).toBeNull();
    mobileList.unmount();

    const mobileDetail = renderWithClient(
      <BotsPage
        routeBotId={SAMPLE_BOT.botId}
        initialBots={[SAMPLE_BOT]}
        initialRooms={[SAMPLE_ROOM]}
      />,
      createMockClient(),
      { withRouter: true },
    );
    expect(await screen.findByTestId("bot-workspace")).toBeTruthy();
    expect(screen.queryByTestId("mobile-bots-list")).toBeNull();
    mobileDetail.unmount();

    mockViewportWidth(1280);
    renderWithClient(
      <BotsPage initialBots={[SAMPLE_BOT]} initialRooms={[SAMPLE_ROOM]} />,
      createMockClient(),
      { withRouter: true },
    );
    expect(await screen.findByTestId("bot-workspace")).toBeTruthy();
    expect(screen.queryByTestId("mobile-bots-list")).toBeNull();
  });
});
