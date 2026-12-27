import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfCompositionListResponse,
  type Project,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotDelegateAf, RoomDelegateAf } from "@/components/bots/bot-delegate-af";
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
      _fallback: T,
    ): T => selector({ projects: PROJECTS }),
  };
});

function makeCompositions(): AfCompositionListResponse {
  return {
    project: "proj-1",
    kit: {
      version: "2.0.0-alpha.2",
      capabilities: ["afdesk/5"],
      supportsCustomWorkflows: true,
      differsFromMachine: false,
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
    customs: [],
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

describe("BotDelegateAf and RoomDelegateAf", () => {
  beforeEach(() => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("submits group room delegation with selected botId, composition, and renders delegated link", async () => {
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

    const openBtn = await screen.findByTestId("room-delegate-af-open");
    expect(openBtn.className).toContain("w-auto");
    expect(openBtn.className).toContain("pointer-coarse:min-h-11");
    fireEvent.click(openBtn);

    await waitFor(() => expect(listMock).toHaveBeenCalledWith("proj-1"));
    const botSelect = screen.getByTestId<HTMLSelectElement>("room-delegate-af-bot");
    expect(botSelect.value).toBe("bot-a");
    fireEvent.change(botSelect, { target: { value: "bot-b" } });
    fireEvent.change(screen.getByTestId("room-delegate-af-task"), {
      target: { value: "로그인 버그 수정" },
    });
    const selector = AF_BUILTIN_COMPOSITION_SEEDS[0]?.id ?? "";
    await waitFor(() =>
      expect(
        screen
          .getByTestId("room-delegate-af-composition")
          .querySelector(`option[value="${selector}"]`),
      ).toBeTruthy(),
    );
    fireEvent.change(screen.getByTestId("room-delegate-af-composition"), {
      target: { value: selector },
    });
    fireEvent.click(screen.getByTestId("room-delegate-af-submit"));

    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toMatch(/\/api\/rooms\/room%201\/delegate-af$/);
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({
      task: "로그인 버그 수정",
      projectId: "proj-1",
      composition: selector,
      botId: "bot-b",
    });

    const result = await screen.findByTestId("room-delegate-af-result");
    expect(result.textContent).toContain("feat/room-task");
    const link = screen.getByRole("link", { name: "프로젝트 열기" });
    expect(link.getAttribute("href")).toBe("/projects/proj-1");
  });

  it("maps tainted, archived, approval_required, and not-delegated room responses", async () => {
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
        jsonResponse({ error: { code: "room_archived", message: "archived" } }, 409),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "approval_required", message: "approval" } }, 409),
      )
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, delegated: false, reason: "queue full" }, 200),
      );
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<RoomDelegateAf roomId="r1" disabled={false} />, client, {
      withRouter: true,
    });

    fireEvent.click(await screen.findByTestId("room-delegate-af-open"));
    expect(screen.queryByTestId("room-delegate-af-bot")).toBeNull();
    fireEvent.change(screen.getByTestId("room-delegate-af-task"), {
      target: { value: "작업 확인" },
    });

    fireEvent.click(screen.getByTestId("room-delegate-af-submit"));
    expect((await screen.findByTestId("room-delegate-af-result")).textContent).toContain(
      "외부 입력이 감지된 그룹",
    );

    fireEvent.click(screen.getByTestId("room-delegate-af-submit"));
    expect((await screen.findByTestId("room-delegate-af-result")).textContent).toContain(
      "보관된 그룹",
    );

    fireEvent.click(screen.getByTestId("room-delegate-af-submit"));
    expect((await screen.findByTestId("room-delegate-af-result")).textContent).toContain(
      "승인 없이 맡길 수 없어요",
    );

    fireEvent.click(screen.getByTestId("room-delegate-af-submit"));
    expect((await screen.findByTestId("room-delegate-af-result")).textContent).toContain(
      "queue full",
    );
    expect(screen.getByRole("link", { name: "프로젝트 열기" })).toBeTruthy();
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

    const openBtn = await screen.findByTestId("bot-delegate-af-open");
    expect(openBtn.className).toContain("w-full");
    fireEvent.click(openBtn);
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
});
