import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BotRosterItem } from "@/components/bots/bot-workspace";
import { postCreateBotRoom } from "@/components/bots/bots-api";
import { BotsPage } from "@/routes/bots";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const TWO_BOTS: BotRosterItem[] = [
  {
    botId: "bot-alpha",
    name: "알파 봇",
    role: "planner",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "gpt-5",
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
  },
  {
    botId: "bot-beta",
    name: "베타 봇",
    role: "reviewer",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "b".repeat(64),
    modelLabel: "gpt-5",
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
  },
];

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Shared 590px ActionSheetDialog migration & scrim separation", () => {
  it("opens 새 그룹 대화 in shared 590px sheet, preserves cancel/Escape with zero POSTs, validates 2+ members, and submits POST /api/bots/rooms", async () => {
    const createRoomCalls: Array<{ url: string; body: unknown }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.endsWith("/api/bots/rooms") && method === "POST") {
        const parsed = typeof init?.body === "string" ? JSON.parse(init.body) : null;
        createRoomCalls.push({ url, body: parsed });
        return jsonResponse({
          ok: true,
          room: {
            roomId: "room-new-1",
            name: "배포 점검",
            mode: "pipeline",
            state: "IDLE",
            memberBotIds: ["bot-alpha", "bot-beta"],
            maxHops: 4,
          },
        });
      }
      if (url.includes("/api/bots/status")) {
        return jsonResponse({
          estop: false,
          runDriverRunning: true,
          classBEnabled: true,
          estopEpoch: 1,
          policyEpoch: 1,
        });
      }
      if (url.includes("/api/bots/packs")) {
        return jsonResponse({ packs: [] });
      }
      if (url.includes("/api/bots/rooms")) {
        return jsonResponse({ rooms: [] });
      }
      if (url.includes("/api/bots/needs-you")) {
        return jsonResponse({ cards: [] });
      }
      if (url.includes("/api/bots/library")) {
        return jsonResponse({ entries: [] });
      }
      if (url.includes("/api/work-board")) {
        return jsonResponse({ items: [] });
      }
      if (url.includes("/api/bots") && method === "GET") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-alpha",
              slug: "bot-alpha",
              displayName: "알파 봇",
              kind: "primary",
              role: "planner",
              state: "active",
              execTier: 0,
              policyEpoch: 1,
              autonomyLevel: 1,
              soulSha256: "a".repeat(64),
            },
            {
              botId: "bot-beta",
              slug: "bot-beta",
              displayName: "베타 봇",
              kind: "custom",
              role: "reviewer",
              state: "active",
              execTier: 0,
              policyEpoch: 1,
              autonomyLevel: 1,
              soulSha256: "b".repeat(64),
            },
          ],
        });
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);

    const trigger = await screen.findByTestId("open-create-room-btn");
    await waitFor(() => {
      expect((trigger as HTMLButtonElement).disabled).toBe(false);
    });

    trigger.focus();
    fireEvent.click(trigger);
    const modal = await screen.findByTestId("room-create-modal");
    expect(modal.getAttribute("data-sheet-width")).toBe("590");
    expect(modal.className).toContain("max-w-[590px]");
    const modalHeader = modal.querySelector('[data-slot="dialog-header"]');
    const modalCloseBtn = within(modal).getByTestId("action-sheet-close-btn");
    expect(modalHeader?.contains(modalCloseBtn)).toBe(true);

    const overlay = document.querySelector('[data-slot="dialog-overlay"]');
    expect(overlay).toBeTruthy();
    expect(overlay?.className).toContain("bg-[var(--sheet-scrim)]");
    expect(overlay?.className).toContain("backdrop-blur-[3px]");

    const submitBtn = within(modal).getByTestId("room-create-submit-btn") as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    fireEvent.click(modalCloseBtn);
    await waitFor(() => {
      expect(screen.queryByTestId("room-create-modal")).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
    expect(createRoomCalls).toHaveLength(0);

    trigger.focus();
    fireEvent.click(trigger);
    const cancelModal = await screen.findByTestId("room-create-modal");
    fireEvent.click(within(cancelModal).getByTestId("room-create-cancel-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("room-create-modal")).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
    expect(createRoomCalls).toHaveLength(0);

    trigger.focus();
    fireEvent.click(trigger);
    const reopened = await screen.findByTestId("room-create-modal");
    fireEvent.keyDown(reopened, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("room-create-modal")).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
    expect(createRoomCalls).toHaveLength(0);

    fireEvent.click(trigger);
    const submitModal = await screen.findByTestId("room-create-modal");
    fireEvent.change(within(submitModal).getByTestId("room-create-name-input"), {
      target: { value: "배포 점검" },
    });
    const betaCheckbox = within(
      within(submitModal).getByTestId("room-member-option-bot-beta"),
    ).getByRole("checkbox");
    fireEvent.click(betaCheckbox);
    expect(
      (within(submitModal).getByTestId("room-create-submit-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.click(betaCheckbox);
    expect(
      (within(submitModal).getByTestId("room-create-submit-btn") as HTMLButtonElement).disabled,
    ).toBe(false);

    fireEvent.click(within(submitModal).getByTestId("room-create-submit-btn"));
    await waitFor(() => {
      expect(createRoomCalls).toHaveLength(1);
    });
    expect(createRoomCalls[0]?.body).toEqual({
      name: "배포 점검",
      memberBotIds: ["bot-alpha", "bot-beta"],
      mode: "pipeline",
      autoRun: false,
    });
  });

  it("rejects empty, whitespace-only, and missing roomId in postCreateBotRoom", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(jsonResponse({ ok: true, room: { roomId: "", name: "Empty" } }))
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, room: { roomId: "   \t\n ", name: "Spaces" } }),
      )
      .mockResolvedValueOnce(jsonResponse({ ok: true, room: { name: "Missing" } }));

    for (const label of ["empty", "whitespace", "missing"]) {
      const res = await postCreateBotRoom({
        name: `Test ${label}`,
        memberBotIds: ["bot-alpha", "bot-beta"],
      });
      expect(res.ok, label).toBe(false);
      if (!res.ok) {
        expect(res.error).toBe("그룹 응답 형식이 올바르지 않습니다.");
      }
    }
  });

  it("keeps the intended room URL after create resolves (device changed)", async () => {
    const prior = useConnectionStore.getState();
    const scope = {
      origin: "http://localhost",
      hostEnvironmentId: "host",
      accountScope: null,
      deviceId: "one",
    };
    useConnectionStore.setState({ draftScope: scope });
    const result = Promise.withResolvers<Response>();
    const room = {
      roomId: "new-room",
      name: "새 점검 방",
      memberBotIds: ["bot-alpha", "bot-beta"],
    };
    const other = { ...room, roomId: "other", name: "다른 방" };
    let posts = 0;
    let created = false;
    let refreshed = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      if (url.endsWith("/api/bots/rooms")) {
        if (init?.method === "POST") {
          posts++;
          return result.promise;
        }
        if (created) refreshed++;
        return jsonResponse({ rooms: created ? [other, room] : [other] });
      }
      if (url.endsWith("/rooms/new-room")) return jsonResponse({ room });
      if (url.endsWith("/rooms/other")) return jsonResponse({ room: other });
      return jsonResponse({});
    });
    const mount = (href: string) => {
      const root = createRootRoute();
      const bots = createRoute({
        getParentRoute: () => root,
        path: "/bots",
        validateSearch: (input) => ({
          room: typeof input.room === "string" ? input.room : undefined,
        }),
        component: () => <BotsPage initialBots={TWO_BOTS} routeRoomId={bots.useSearch().room} />,
      });
      const history = createMemoryHistory({ initialEntries: [href] });
      const router = createRouter({ routeTree: root.addChildren([bots]), history });
      renderWithClient(<RouterProvider router={router} />);
      return { history };
    };
    try {
      const { history } = mount("/bots");
      fireEvent.click(await screen.findByTestId("open-create-room-btn"));
      fireEvent.change(await screen.findByTestId("room-create-name-input"), {
        target: { value: room.name },
      });
      fireEvent.click(screen.getByTestId("room-create-submit-btn"));
      await waitFor(() => expect(posts).toBe(1));
      act(() => {
        useConnectionStore.setState({ draftScope: { ...scope, deviceId: "two" } });
      });
      await waitFor(() => expect(screen.queryByTestId("room-create-modal")).toBeNull());
      expect(screen.queryByTestId("room-create-submit-btn")).toBeNull();
      await act(async () => {
        created = true;
        result.resolve(jsonResponse({ ok: true, room }));
      });
      expect(history.location.href).toBe("/bots");
      expect(refreshed).toBe(0);
      expect(screen.queryByRole("heading", { name: room.name })).toBeNull();
    } finally {
      useConnectionStore.setState(prior);
    }
  });
});
