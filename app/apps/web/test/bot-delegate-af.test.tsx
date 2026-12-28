import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfCompositionListResponse,
  type Project,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotDelegateAf, RoomDelegateAf } from "@/components/bots/bot-delegate-af";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PROJECTS: readonly Project[] = [
  {
    id: "proj-1",
    name: "Alpha",
    path: "/tmp/alpha",
    defaultBranch: "main",
    createdAt: "2026-01-01T00:00:00.000Z",
  } as Project,
];

vi.mock("@/lib/queries", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/queries")>();
  return {
    ...actual,
    useOptionalSnapshotData: <T,>(
      selector: (s: { projects: readonly Project[] }) => T,
      fallback: T,
    ): T => {
      try {
        const value = selector({ projects: PROJECTS });
        return value === undefined ? fallback : value;
      } catch {
        return fallback;
      }
    },
  };
});

function makeCompositions(
  kitOverrides: Partial<AfCompositionListResponse["kit"]> = {},
  customs: AfCompositionListResponse["customs"] = [],
): AfCompositionListResponse {
  return {
    project: "proj-1",
    kit: {
      version: "2.0.0-alpha.2",
      capabilities: ["afdesk/5"],
      supportsCustomWorkflows: true,
      differsFromMachine: false,
      ...kitOverrides,
    },
    hasLiveRuns: false,
    activeRunCount: 0,
    builtins: AF_BUILTIN_COMPOSITION_SEEDS.slice(0, 1).map((seed) => ({
      id: seed.id,
      selector: seed.id,
      source: "builtin" as const,
      readOnly: true,
      cloneable: seed.cloneable,
      label: seed.label,
      summary: seed.summary,
      disposition: seed.disposition,
      relPath: null,
      yaml: seed.yaml,
      sha256: "a".repeat(64),
      valid: true,
      errors: [],
      nodes: [...seed.nodes],
      edges: [...seed.edges],
      nodesSummary: seed.nodes.map((n) => ({
        name: n.name,
        kind: n.kind,
        collector: n.collector,
      })),
      hasActiveRun: false,
    })),
    customs,
  };
}

function makeCustomItem(
  id: string,
  disposition: "pr" | "report",
  valid = true,
): AfCompositionListResponse["customs"][number] {
  return {
    id,
    selector: id,
    source: "custom",
    readOnly: false,
    cloneable: false,
    label: id,
    summary: id,
    disposition,
    relPath: `.agent-flow/workflows/${id}.yaml`,
    yaml: null,
    sha256: "b".repeat(64),
    valid,
    errors: [],
    hasActiveRun: false,
  };
}

function makeBot(overrides: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-a",
    name: "정리 봇",
    role: "ops",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 3,
    soulSha256: "sha",
    modelLabel: "m",
    harnessLabel: "default",
    ephemeralSessions: [],
    computerState: "bot_control",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function RoomMemberDropHarness() {
  const [members, setMembers] = useState([
    { botId: "bot-a", name: "정리 봇" },
    { botId: "bot-b", name: "구현 봇" },
  ]);
  return (
    <>
      <button
        type="button"
        data-testid="drop-bot-b"
        onClick={() => setMembers([{ botId: "bot-a", name: "정리 봇" }])}
      >
        drop
      </button>
      <RoomDelegateAf roomId="r1" members={members} disabled={false} />
    </>
  );
}

describe("BotDelegateAf and RoomDelegateAf", () => {
  beforeEach(() => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("submits group room delegation to /api/bots/rooms/:id/delegate-af with selected botId and renders delegated link", async () => {
    const client = createMockClient();
    const listMock = vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositions());
    const fetchMock = vi.fn(async () =>
      jsonResponse({
        ok: true,
        delegated: true,
        afRunId: "run-42",
        branch: "feat/room-task",
      }),
    );
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <RoomDelegateAf
        roomId="room 1"
        members={[
          { botId: "bot-a", name: "정리 봇" },
          { botId: "bot-b", name: "구현 봇" },
        ]}
        disabled={false}
      />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("room-delegate-af-open"));
    expect(screen.getByTestId("room-delegate-af-dialog")).toBeTruthy();

    await waitFor(() => expect(listMock).toHaveBeenCalledWith("proj-1"));
    const botSelect = screen.getByTestId<HTMLSelectElement>("room-delegate-af-bot");
    expect(botSelect.value).toBe("bot-a");
    fireEvent.change(botSelect, { target: { value: "bot-b" } });
    fireEvent.change(screen.getByTestId("bot-delegate-af-task"), {
      target: { value: "로그인 버그 수정" },
    });
    const selector = AF_BUILTIN_COMPOSITION_SEEDS[0]?.id ?? "";
    await waitFor(() =>
      expect(
        screen
          .getByTestId("bot-delegate-af-composition")
          .querySelector(`option[value="${selector}"]`),
      ).toBeTruthy(),
    );
    fireEvent.change(screen.getByTestId("bot-delegate-af-composition"), {
      target: { value: selector },
    });
    fireEvent.click(screen.getByTestId("bot-delegate-af-submit"));

    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toMatch(/\/api\/bots\/rooms\/room%201\/delegate-af$/);
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({
      task: "로그인 버그 수정",
      projectId: "proj-1",
      composition: selector,
      botId: "bot-b",
    });

    const result = await screen.findByTestId("bot-delegate-af-result");
    expect(result.textContent).toContain("feat/room-task");
    const link = screen.getByRole("link", { name: "프로젝트 열기" });
    expect(link.getAttribute("href")).toBe("/projects/proj-1");
  });

  it("clears selected bot and blocks submit when the selected member disappears while open", async () => {
    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositions());

    renderWithClient(<RoomMemberDropHarness />, client, { withRouter: true });

    fireEvent.click(await screen.findByTestId("room-delegate-af-open"));
    const botSelect = screen.getByTestId<HTMLSelectElement>("room-delegate-af-bot");
    fireEvent.change(botSelect, { target: { value: "bot-b" } });
    fireEvent.change(screen.getByTestId("bot-delegate-af-task"), {
      target: { value: "작업 확인" },
    });
    const submitBtn = screen.getByTestId<HTMLButtonElement>("bot-delegate-af-submit");
    expect(submitBtn.disabled).toBe(false);

    fireEvent.click(screen.getByTestId("drop-bot-b"));

    expect(screen.getByTestId<HTMLSelectElement>("room-delegate-af-bot").value).toBe("");
    expect(screen.getByTestId<HTMLButtonElement>("bot-delegate-af-submit").disabled).toBe(true);

    fireEvent.change(screen.getByTestId("room-delegate-af-bot"), {
      target: { value: "bot-a" },
    });
    expect(screen.getByTestId<HTMLButtonElement>("bot-delegate-af-submit").disabled).toBe(false);
  });

  it("shows tainted room pre-notice and project link before submit and disables submit", async () => {
    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositions());
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <RoomDelegateAf
        roomId="r-tainted"
        members={[{ botId: "bot-a", name: "정리 봇" }]}
        tainted
        disabled={false}
      />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("room-delegate-af-open"));
    expect((await screen.findByTestId("bot-delegate-af-result")).textContent).toContain(
      "외부 입력이 감지된 그룹",
    );
    expect(screen.getByTestId<HTMLButtonElement>("bot-delegate-af-submit").disabled).toBe(true);
    expect(screen.getByRole("link", { name: "프로젝트 열기" }).getAttribute("href")).toBe(
      "/projects/proj-1",
    );
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("maps room refusal codes and not-delegated responses with project link where applicable", async () => {
    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositions());

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        jsonResponse(
          { error: { code: "tainted_room_confirmation_required", message: "confirm" } },
          409,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "approval_required", message: "approval" } }, 409),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "room_archived", message: "archived" } }, 409),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "bot_not_room_member", message: "not member" } }, 403),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "bot_id_required", message: "missing bot" } }, 400),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "bot_not_active", message: "paused" } }, 409),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "af_delegate_denied", message: "denied" } }, 403),
      )
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, delegated: false, reason: "queue full" }, 200),
      );
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <RoomDelegateAf
        roomId="r1"
        members={[{ botId: "bot-a", name: "정리 봇" }]}
        disabled={false}
      />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("room-delegate-af-open"));
    fireEvent.change(screen.getByTestId("bot-delegate-af-task"), {
      target: { value: "작업 확인" },
    });

    const cases = [
      { text: "외부 입력이 감지된 그룹", hasLink: true },
      { text: "승인 없이 맡길 수 없어요", hasLink: true },
      { text: "보관된 그룹", hasLink: false },
      { text: "참여 멤버가 아니에요", hasLink: false },
      { text: "작업을 맡길 봇을 먼저 골라 주세요", hasLink: false },
      { text: "멈춰 있거나 비활성 상태", hasLink: false },
      { text: "현재 정책으로는 이 봇에게 코드 작업을 맡길 수 없어요", hasLink: false },
      { text: "queue full", hasLink: true },
    ];

    for (const item of cases) {
      fireEvent.click(screen.getByTestId("bot-delegate-af-submit"));
      await waitFor(() =>
        expect(screen.getByTestId("bot-delegate-af-result").textContent).toContain(item.text),
      );
      if (item.hasLink) {
        expect(screen.getByRole("link", { name: "프로젝트 열기" }).getAttribute("href")).toBe(
          "/projects/proj-1",
        );
      } else {
        expect(screen.queryByRole("link", { name: "프로젝트 열기" })).toBeNull();
      }
    }
  });

  it("filters room delegate members to active autonomyLevel 3 bots and disables when none or archived", async () => {
    const client = createMockClient();
    const bots: BotRosterItem[] = [
      makeBot({ botId: "b-level2", name: "자율2 봇", autonomyLevel: 2, status: "idle" }),
      makeBot({ botId: "b-paused", name: "멈춤3 봇", autonomyLevel: 3, status: "paused" }),
      makeBot({ botId: "b-ok", name: "위임가능 봇", autonomyLevel: 3, status: "idle" }),
    ];

    renderWithClient(
      <BotWorkspace
        bots={bots}
        rooms={[
          {
            roomId: "r-mixed",
            name: "혼합 방",
            memberCount: 3,
            members: ["b-level2", "b-paused", "b-ok"],
            activeChainStatus: "idle",
          },
        ]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={vi.fn()}
        selectedRoomId="r-mixed"
      />,
      client,
      { withRouter: true },
    );

    const openBtn = await screen.findByTestId<HTMLButtonElement>("room-delegate-af-open");
    expect(openBtn.disabled).toBe(false);
    fireEvent.click(openBtn);
    const options = Array.from(
      screen.getByTestId<HTMLSelectElement>("room-delegate-af-bot").options,
    ).map((opt) => opt.value);
    expect(options).toEqual(["b-ok"]);
  });

  it("disables room delegate button when all members are paused/ineligible or chain is archived", async () => {
    const client = createMockClient();
    const bots: BotRosterItem[] = [
      makeBot({ botId: "b-level2", name: "자율2 봇", autonomyLevel: 2, status: "idle" }),
      makeBot({ botId: "b-paused", name: "멈춤3 봇", autonomyLevel: 3, status: "paused" }),
    ];

    const first = renderWithClient(
      <BotWorkspace
        bots={bots}
        rooms={[
          {
            roomId: "r-none",
            name: "비활성 방",
            memberCount: 2,
            members: ["b-level2", "b-paused"],
            activeChainStatus: "idle",
          },
        ]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={vi.fn()}
        selectedRoomId="r-none"
      />,
      client,
      { withRouter: true },
    );

    expect((await screen.findByTestId<HTMLButtonElement>("room-delegate-af-open")).disabled).toBe(
      true,
    );
    first.unmount();

    renderWithClient(
      <BotWorkspace
        bots={[makeBot({ botId: "b-ok", name: "위임가능 봇", autonomyLevel: 3, status: "idle" })]}
        rooms={[
          {
            roomId: "r-arch",
            name: "보관 방",
            memberCount: 1,
            members: ["b-ok"],
            activeChainStatus: "archived",
          },
        ]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={vi.fn()}
        selectedRoomId="r-arch"
      />,
      client,
      { withRouter: true },
    );

    expect((await screen.findByTestId<HTMLButtonElement>("room-delegate-af-open")).disabled).toBe(
      true,
    );
  });

  it("keeps 1:1 BotDelegateAf contract and test IDs unchanged", async () => {
    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositions());
    const fetchMock = vi.fn(async () =>
      jsonResponse({
        ok: true,
        delegated: true,
        branch: "feat/bot-task",
      }),
    );
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <BotDelegateAf botId="bot-1" conversationId="conv-9" disabled={false} />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("bot-delegate-af-open"));
    expect(screen.getByTestId("bot-delegate-af-dialog")).toBeTruthy();
    fireEvent.change(screen.getByTestId("bot-delegate-af-task"), {
      target: { value: "테스트 작성" },
    });
    fireEvent.click(screen.getByTestId("bot-delegate-af-submit"));

    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toMatch(/\/api\/bots\/bot-1\/delegate-af$/);
    expect(JSON.parse(String(init.body))).toEqual({
      task: "테스트 작성",
      projectId: "proj-1",
      conversationId: "conv-9",
    });
    expect((await screen.findByTestId("bot-delegate-af-result")).textContent).toContain(
      "feat/bot-task",
    );
  });

  it("filters custom compositions by afdesk/5 and afdesk/12 kit capabilities and resets stale selection", async () => {
    const builtinSelector = AF_BUILTIN_COMPOSITION_SEEDS[0]?.id ?? "";
    const customs = [
      makeCustomItem("custom-pr", "pr"),
      makeCustomItem("custom-report", "report"),
      makeCustomItem("custom-pr-invalid", "pr", false),
    ];

    const listCases = [
      {
        name: "afdesk/5-only",
        kit: {
          capabilities: ["afdesk/5"],
          supportsCustomWorkflows: true,
          supportsCustomReportWorkflows: false,
        },
        expected: ["", builtinSelector, "custom-pr"],
      },
      {
        name: "afdesk/12",
        kit: {
          capabilities: ["afdesk/5", "afdesk/12"],
          supportsCustomWorkflows: true,
          supportsCustomReportWorkflows: true,
        },
        expected: ["", builtinSelector, "custom-pr", "custom-report"],
      },
      {
        name: "pre-afdesk/5",
        kit: {
          capabilities: [],
          supportsCustomWorkflows: false,
          supportsCustomReportWorkflows: false,
        },
        expected: ["", builtinSelector],
      },
    ];

    for (const testCase of listCases) {
      const client = createMockClient();
      vi.spyOn(client, "listAfCompositions").mockResolvedValue(
        makeCompositions(testCase.kit, customs),
      );
      const rendered = renderWithClient(<BotDelegateAf botId="bot-1" disabled={false} />, client, {
        withRouter: true,
      });

      fireEvent.click(await screen.findByTestId("bot-delegate-af-open"));
      await waitFor(() => {
        const values = Array.from(
          screen.getByTestId<HTMLSelectElement>("bot-delegate-af-composition").options,
        ).map((opt) => opt.value);
        expect(values, testCase.name).toEqual(testCase.expected);
      });
      rendered.unmount();
    }

    const client = createMockClient();
    const listMock = vi
      .spyOn(client, "listAfCompositions")
      .mockResolvedValueOnce(
        makeCompositions(
          {
            capabilities: ["afdesk/5", "afdesk/12"],
            supportsCustomWorkflows: true,
            supportsCustomReportWorkflows: true,
          },
          customs,
        ),
      )
      .mockResolvedValueOnce(
        makeCompositions(
          {
            capabilities: ["afdesk/5"],
            supportsCustomWorkflows: true,
            supportsCustomReportWorkflows: false,
          },
          customs,
        ),
      );
    const fetchMock = vi.fn(async () =>
      jsonResponse({
        ok: true,
        delegated: true,
        branch: "feat/default-after-downgrade",
      }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const rendered = renderWithClient(<BotDelegateAf botId="bot-1" disabled={false} />, client, {
      withRouter: true,
    });

    fireEvent.click(await screen.findByTestId("bot-delegate-af-open"));
    await waitFor(() =>
      expect(
        screen
          .getByTestId("bot-delegate-af-composition")
          .querySelector('option[value="custom-report"]'),
      ).toBeTruthy(),
    );
    const select = screen.getByTestId<HTMLSelectElement>("bot-delegate-af-composition");
    fireEvent.change(select, { target: { value: "custom-report" } });
    expect(select.value).toBe("custom-report");

    await act(async () => {
      await rendered.queryClient.invalidateQueries({ queryKey: ["af-compositions", "proj-1"] });
    });

    await waitFor(() => expect(listMock).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(
        screen
          .getByTestId("bot-delegate-af-composition")
          .querySelector('option[value="custom-report"]'),
      ).toBeNull(),
    );
    expect(screen.getByTestId<HTMLSelectElement>("bot-delegate-af-composition").value).toBe("");

    fireEvent.change(screen.getByTestId("bot-delegate-af-task"), {
      target: { value: "기본 흐름 제출" },
    });
    fireEvent.click(screen.getByTestId("bot-delegate-af-submit"));

    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(JSON.parse(String(init.body))).toEqual({
      task: "기본 흐름 제출",
      projectId: "proj-1",
    });
  });
});
