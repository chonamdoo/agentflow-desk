import { act, cleanup, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

interface MockSidebarPayload {
  bots: Array<{
    botId: string;
    slug: string;
    displayName: string;
    kind: string;
    role: string;
    soulSha256: string;
    autonomyLevel: number;
    execTier: number;
    policyEpoch: number;
    state: string;
  }>;
  rooms: Array<{
    roomId: string;
    name: string;
    memberCount: number;
    activeChainStatus: "idle" | "running" | "halted_loop";
  }>;
}

function mockSidebarBotsFetch(payload: MockSidebarPayload) {
  return vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
    if (path === "/api/bots") {
      return new Response(JSON.stringify({ bots: payload.bots }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }
    if (path === "/api/bots/rooms") {
      return new Response(JSON.stringify({ rooms: payload.rooms }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }
    if (path === "/api/bots/approvals") {
      return new Response(JSON.stringify({ cards: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }
    return new Response(JSON.stringify({}), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  });
}

const SAMPLE_BOT_ALPHA: MockSidebarPayload["bots"][number] = {
  botId: "bot-alpha",
  slug: "alpha-bot",
  displayName: "리서치 봇",
  kind: "specialist",
  role: "자료 조사",
  soulSha256: "a".repeat(64),
  autonomyLevel: 1,
  execTier: 1,
  policyEpoch: 1,
  state: "active",
};

const SAMPLE_BOTS: MockSidebarPayload["bots"] = [
  SAMPLE_BOT_ALPHA,
  {
    botId: "bot-beta",
    slug: "beta-bot",
    displayName: "요약 봇",
    kind: "specialist",
    role: "문서 요약",
    soulSha256: "b".repeat(64),
    autonomyLevel: 1,
    execTier: 1,
    policyEpoch: 1,
    state: "running",
  },
];

const SAMPLE_ROOM_LAUNCH: MockSidebarPayload["rooms"][number] = {
  roomId: "room-launch",
  name: "출시 준비 방",
  memberCount: 3,
  activeChainStatus: "idle",
};

const SAMPLE_ROOMS: MockSidebarPayload["rooms"] = [
  SAMPLE_ROOM_LAUNCH,
  {
    roomId: "room-ops",
    name: "운영 회의 방",
    memberCount: 2,
    activeChainStatus: "running",
  },
];

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  act(() => {
    useLocaleStore.getState().setLanguage("en");
  });
});

describe("Sidebar bots and group rooms separation", () => {
  it("renders bots and group rooms in separate peer sections with rooms below bots", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    mockSidebarBotsFetch({ bots: SAMPLE_BOTS, rooms: SAMPLE_ROOMS });

    renderWithClient(<Sidebar width={260} enableLiveBots />, createMockClient(), {
      withRouter: true,
    });

    const botsSection = await screen.findByTestId("sidebar-bots-section");
    const roomsSection = await screen.findByTestId("sidebar-rooms-section");

    await within(botsSection).findByText("리서치 봇");
    await within(botsSection).findByText("요약 봇");
    await within(roomsSection).findByText("출시 준비 방");
    await within(roomsSection).findByText("운영 회의 방");

    expect(within(botsSection).queryByText("출시 준비 방")).toBeNull();
    expect(within(botsSection).queryByText("운영 회의 방")).toBeNull();
    expect(within(roomsSection).queryByText("리서치 봇")).toBeNull();
    expect(within(roomsSection).queryByText("요약 봇")).toBeNull();

    expect(botsSection.contains(roomsSection)).toBe(false);
    expect(roomsSection.contains(botsSection)).toBe(false);
    expect(
      botsSection.compareDocumentPosition(roomsSection) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    expect(within(botsSection).getByTestId("sidebar-add-bot-btn")).toBeTruthy();
    expect(within(roomsSection).queryByTestId("sidebar-rooms-empty")).toBeNull();
  });

  it("shows localized empty state when there are no group rooms", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    mockSidebarBotsFetch({ bots: SAMPLE_BOTS, rooms: [] });

    renderWithClient(<Sidebar width={260} enableLiveBots />, createMockClient(), {
      withRouter: true,
    });

    const roomsSection = await screen.findByTestId("sidebar-rooms-section");
    await within(screen.getByTestId("sidebar-bots-section")).findByText("리서치 봇");

    expect(within(roomsSection).getByTestId("sidebar-rooms-empty").textContent).toBe(
      "열린 그룹 대화가 없습니다",
    );

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    expect(within(roomsSection).getByTestId("sidebar-rooms-empty").textContent).toBe(
      "No group chats yet",
    );

    const roomsToggle = within(roomsSection).getByTestId("sidebar-rooms-toggle");
    fireEvent.click(roomsToggle);
    expect(within(roomsSection).queryByTestId("sidebar-rooms-empty")).toBeNull();
    expect(within(roomsSection).getByTestId("sidebar-rooms-collapsed-count").textContent).toBe("0");
  });

  it("collapses and expands bots and group rooms independently with collapsed counts", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    mockSidebarBotsFetch({ bots: SAMPLE_BOTS, rooms: SAMPLE_ROOMS });

    renderWithClient(<Sidebar width={260} enableLiveBots />, createMockClient(), {
      withRouter: true,
    });

    const botsSection = await screen.findByTestId("sidebar-bots-section");
    const roomsSection = await screen.findByTestId("sidebar-rooms-section");
    await within(botsSection).findByText("리서치 봇");
    await within(roomsSection).findByText("출시 준비 방");

    const botsToggle = within(botsSection).getByTestId("sidebar-bots-toggle");
    const roomsToggle = within(roomsSection).getByTestId("sidebar-rooms-toggle");

    expect(botsToggle.getAttribute("aria-expanded")).toBe("true");
    expect(roomsToggle.getAttribute("aria-expanded")).toBe("true");
    expect(within(botsSection).queryByTestId("sidebar-bots-collapsed-count")).toBeNull();
    expect(within(roomsSection).queryByTestId("sidebar-rooms-collapsed-count")).toBeNull();

    fireEvent.click(botsToggle);
    expect(botsToggle.getAttribute("aria-expanded")).toBe("false");
    expect(within(botsSection).queryByText("리서치 봇")).toBeNull();
    expect(within(botsSection).queryByText("요약 봇")).toBeNull();
    expect(within(botsSection).getByTestId("sidebar-bots-collapsed-count").textContent).toBe("2");
    expect(within(roomsSection).getByText("출시 준비 방")).toBeTruthy();
    expect(within(roomsSection).getByText("운영 회의 방")).toBeTruthy();

    fireEvent.click(roomsToggle);
    expect(roomsToggle.getAttribute("aria-expanded")).toBe("false");
    expect(within(roomsSection).queryByText("출시 준비 방")).toBeNull();
    expect(within(roomsSection).queryByText("운영 회의 방")).toBeNull();
    expect(within(roomsSection).getByTestId("sidebar-rooms-collapsed-count").textContent).toBe("2");
    expect(within(botsSection).queryByText("리서치 봇")).toBeNull();

    fireEvent.click(botsToggle);
    expect(botsToggle.getAttribute("aria-expanded")).toBe("true");
    expect(within(botsSection).getByText("리서치 봇")).toBeTruthy();
    expect(within(botsSection).queryByTestId("sidebar-bots-collapsed-count")).toBeNull();
    expect(within(roomsSection).queryByText("출시 준비 방")).toBeNull();

    fireEvent.click(roomsToggle);
    expect(roomsToggle.getAttribute("aria-expanded")).toBe("true");
    expect(within(roomsSection).getByText("출시 준비 방")).toBeTruthy();
    expect(within(roomsSection).queryByTestId("sidebar-rooms-collapsed-count")).toBeNull();
  });

  it("maintains non-clipping flex truncation and non-shrinking action/count layout across narrow and wide widths", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    mockSidebarBotsFetch({
      bots: [
        {
          ...SAMPLE_BOT_ALPHA,
          displayName: "아주 긴 이름의 리서치 및 분석 전담 에이전트 봇",
        },
      ],
      rooms: [
        {
          ...SAMPLE_ROOM_LAUNCH,
          name: "아주 긴 이름의 분기 출시 및 배포 점검 그룹 대화방",
        },
      ],
    });

    for (const width of [180, 360]) {
      const view = renderWithClient(<Sidebar width={width} enableLiveBots />, createMockClient(), {
        withRouter: true,
      });

      const aside = await screen.findByTestId("app-sidebar");
      expect(aside.style.width).toBe(`${width}px`);

      const botsSection = screen.getByTestId("sidebar-bots-section");
      const roomsSection = screen.getByTestId("sidebar-rooms-section");
      const botName = await within(botsSection).findByText(
        "아주 긴 이름의 리서치 및 분석 전담 에이전트 봇",
      );
      const roomName = await within(roomsSection).findByText(
        "아주 긴 이름의 분기 출시 및 배포 점검 그룹 대화방",
      );

      expect(botsSection.className).toContain("min-w-0");
      expect(roomsSection.className).toContain("min-w-0");
      expect(botName.className).toContain("min-w-0");
      expect(botName.className).toContain("truncate");
      expect(roomName.className).toContain("min-w-0");
      expect(roomName.className).toContain("truncate");

      const botsToggle = within(botsSection).getByTestId("sidebar-bots-toggle");
      const roomsToggle = within(roomsSection).getByTestId("sidebar-rooms-toggle");
      const addBotBtn = within(botsSection).getByTestId("sidebar-add-bot-btn");

      expect(botsToggle.className).toContain("min-w-0");
      expect(botsToggle.className).toContain("flex-1");
      expect(roomsToggle.className).toContain("min-w-0");
      expect(roomsToggle.className).toContain("flex-1");
      expect(addBotBtn.className).toContain("shrink-0");

      fireEvent.click(botsToggle);
      fireEvent.click(roomsToggle);

      const botsCount = within(botsSection).getByTestId("sidebar-bots-collapsed-count");
      const roomsCount = within(roomsSection).getByTestId("sidebar-rooms-collapsed-count");
      expect(botsCount.textContent).toBe("1");
      expect(roomsCount.textContent).toBe("1");
      expect(botsCount.className).toContain("shrink-0");
      expect(roomsCount.className).toContain("shrink-0");

      view.unmount();
    }
  });
});
