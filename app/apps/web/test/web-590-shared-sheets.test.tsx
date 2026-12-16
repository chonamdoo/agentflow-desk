import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
} from "@/components/bots/bot-workspace";
import { mapBotStateToStatus, postCreateBotRoom } from "@/components/bots/bots-api";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { ActionSheetDialog } from "@/components/ui/design-system";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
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
  it("opens reply-target selector in 590px sheet with --sheet-scrim, handles Escape/cancel without mutating target, supports keyboard nav, and selects recipient", async () => {
    const room: BotRoomSummary = {
      roomId: "room-sheet-1",
      name: "배포 점검 방",
      memberCount: 2,
      members: ["bot-alpha", "bot-beta"],
      activeChainStatus: "idle",
      workspacePath: "/tmp/deploy-check",
      messages: [],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={TWO_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-sheet-1"
          onSendRoomMessage={vi.fn()}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const pill = screen.getByTestId("room-reply-target-pill");
    expect(pill.textContent).toBe("답장: 자동");
    pill.focus();
    fireEvent.click(pill);

    const sheet = await screen.findByTestId("room-reply-target-menu");
    expect(sheet.getAttribute("data-sheet-width")).toBe("590");
    expect(sheet.className).toContain("max-w-[590px]");
    expect(sheet.getAttribute("role")).toBe("dialog");

    const sheetHeader = sheet.querySelector('[data-slot="dialog-header"]');
    const closeBtn = within(sheet).getByTestId("action-sheet-close-btn");
    expect(sheetHeader?.contains(closeBtn)).toBe(true);
    expect(sheet.querySelectorAll('[data-slot="dialog-close"]')).toHaveLength(1);
    expect(ActionSheetDialog).toBeTypeOf("function");

    const overlay = document.querySelector('[data-slot="dialog-overlay"]');
    expect(overlay).toBeTruthy();
    expect(overlay?.className).toContain("bg-[var(--sheet-scrim)]");
    expect(overlay?.className).toContain("backdrop-blur-[3px]");

    const autoOpt = within(sheet).getByTestId("room-reply-option-auto");
    const allOpt = within(sheet).getByTestId("room-reply-option-all");
    autoOpt.focus();
    fireEvent.keyDown(autoOpt, { key: "ArrowDown" });
    expect(document.activeElement).toBe(allOpt);
    fireEvent.keyDown(allOpt, { key: "ArrowUp" });
    expect(document.activeElement).toBe(autoOpt);

    fireEvent.keyDown(sheet, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("room-reply-target-menu")).toBeNull();
      expect(document.activeElement).toBe(pill);
    });
    expect(pill.textContent).toBe("답장: 자동");

    pill.focus();
    fireEvent.click(pill);
    const reopened = await screen.findByTestId("room-reply-target-menu");
    fireEvent.click(within(reopened).getByTestId("room-reply-cancel-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("room-reply-target-menu")).toBeNull();
      expect(document.activeElement).toBe(pill);
    });
    expect(pill.textContent).toBe("답장: 자동");

    pill.focus();
    fireEvent.click(pill);
    const selectSheet = await screen.findByTestId("room-reply-target-menu");
    fireEvent.click(within(selectSheet).getByTestId("room-reply-option-bot-bot-beta"));
    await waitFor(() => {
      expect(screen.queryByTestId("room-reply-target-menu")).toBeNull();
      expect(document.activeElement).toBe(pill);
    });
    expect(pill.textContent).toBe("답장: 베타 봇");
  });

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

  it("keeps AlertDialog overlay on --modal-scrim with zero backdrop-blur separate from 590px sheets", () => {
    render(
      <AlertDialog open onOpenChange={vi.fn()}>
        <AlertDialogContent data-testid="starter-overwrite-dialog">
          <AlertDialogHeader>
            <AlertDialogTitle>작성 중인 내용 확인</AlertDialogTitle>
            <AlertDialogDescription>기존 초안을 유지할지 선택하세요.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>취소</AlertDialogCancel>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>,
    );

    const overlay = document.querySelector('[data-slot="alert-dialog-overlay"]');
    expect(overlay).toBeTruthy();
    expect(overlay?.className).toContain("bg-[var(--modal-scrim)]");
    expect(overlay?.className).not.toContain("backdrop-blur");
    expect(overlay?.className).not.toContain("--sheet-scrim");
    expect(mapBotStateToStatus(undefined)).toBe("idle");
    expect(mapBotStateToStatus(null)).toBe("idle");
    expect(mapBotStateToStatus("paused")).toBe("paused");
    expect(mapBotStateToStatus("estopped")).toBe("paused");
  });

  it("omits aria-describedby without a description so Radix reports no missing description", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const { rerender } = render(
      <ActionSheetDialog open onOpenChange={vi.fn()} title="운영 오류" testId="sheet-no-desc">
        <p>본문</p>
      </ActionSheetDialog>,
    );
    expect(screen.getByTestId("sheet-no-desc").hasAttribute("aria-describedby")).toBe(false);
    expect(warn.mock.calls.flat().join(" ")).not.toContain("aria-describedby");

    rerender(
      <ActionSheetDialog
        open
        onOpenChange={vi.fn()}
        title="운영 오류"
        description="설명"
        testId="sheet-no-desc"
      >
        <p>본문</p>
      </ActionSheetDialog>,
    );
    const describedBy = screen.getByTestId("sheet-no-desc").getAttribute("aria-describedby");
    expect(describedBy ? document.getElementById(describedBy)?.textContent : null).toBe("설명");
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

  it("keeps newly created room selected and loads its detail across concurrent triggerRefresh rooms reload", async () => {
    let roomsGetCount = 0;
    let trackPostSubmitDetails = false;
    const roomDetailCalls: string[] = [];
    const postSubmitDetailCalls: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.endsWith("/api/bots/rooms") && method === "POST") {
        return jsonResponse({
          ok: true,
          room: {
            roomId: "room-new-race-1",
            name: "새 점검 방",
            mode: "pipeline",
            state: "IDLE",
            memberBotIds: ["bot-alpha", "bot-beta"],
            maxHops: 4,
          },
        });
      }
      if (/\/api\/bots\/rooms\/[^/?]+$/.test(url) && method === "GET") {
        const roomId = url.split("/").pop() ?? "";
        roomDetailCalls.push(roomId);
        if (trackPostSubmitDetails) {
          postSubmitDetailCalls.push(roomId);
        }
        return jsonResponse({
          room: {
            roomId,
            name: roomId === "room-new-race-1" ? "새 점검 방" : "기존 방",
            mode: "pipeline",
            state: "IDLE",
            memberBotIds: ["bot-alpha", "bot-beta"],
            messages: [],
          },
        });
      }
      if (url.includes("/api/bots/rooms") && method === "GET") {
        roomsGetCount += 1;
        if (roomsGetCount === 1) {
          return jsonResponse({
            rooms: [
              {
                roomId: "room-old-1",
                name: "기존 방",
                mode: "pipeline",
                state: "IDLE",
                memberBotIds: ["bot-alpha", "bot-beta"],
              },
            ],
          });
        }
        return jsonResponse({
          rooms: [
            {
              roomId: "room-old-1",
              name: "기존 방",
              mode: "pipeline",
              state: "IDLE",
              memberBotIds: ["bot-alpha", "bot-beta"],
            },
            {
              roomId: "room-new-race-1",
              name: "새 점검 방",
              mode: "pipeline",
              state: "IDLE",
              memberBotIds: ["bot-alpha", "bot-beta"],
            },
          ],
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
      if (url.includes("/api/bots/packs")) return jsonResponse({ packs: [] });
      if (url.includes("/api/bots/needs-you")) return jsonResponse({ cards: [] });
      if (url.includes("/api/bots/library")) return jsonResponse({ entries: [] });
      if (url.includes("/api/work-board")) return jsonResponse({ items: [] });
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

    renderWithClient(<BotsPage routeRoomId="room-old-1" />);
    const initialThreadView = await screen.findByTestId("room-thread-view");
    await waitFor(() => {
      expect(within(initialThreadView).getByRole("heading", { name: "기존 방" })).toBeTruthy();
    });

    const trigger = await screen.findByTestId("open-create-room-btn");
    await waitFor(() => {
      expect((trigger as HTMLButtonElement).disabled).toBe(false);
    });

    fireEvent.click(trigger);
    const modal = await screen.findByTestId("room-create-modal");
    fireEvent.change(within(modal).getByTestId("room-create-name-input"), {
      target: { value: "새 점검 방" },
    });
    trackPostSubmitDetails = true;
    fireEvent.click(within(modal).getByTestId("room-create-submit-btn"));

    await waitFor(() => {
      expect(screen.queryByTestId("room-create-modal")).toBeNull();
      expect(roomsGetCount).toBeGreaterThanOrEqual(2);
      expect(postSubmitDetailCalls).toContain("room-new-race-1");
      expect(
        within(screen.getByTestId("room-thread-view")).getByRole("heading", { name: "새 점검 방" }),
      ).toBeTruthy();
    });
    expect(roomDetailCalls).toContain("room-old-1");
    expect(postSubmitDetailCalls).not.toContain("room-old-1");
    expect(postSubmitDetailCalls.at(-1)).toBe("room-new-race-1");
  });

  it.each(["created", "other room", "dismissed", "device changed", "reopened"] as const)(
    "keeps the intended room URL after create resolves (%s)",
    async (scenario) => {
      const prior = useConnectionStore.getState();
      const scope = {
        origin: "http://localhost",
        hostEnvironmentId: "host",
        accountScope: null,
        deviceId: "one",
      };
      useConnectionStore.setState({ draftScope: scope });
      const result = Promise.withResolvers<Response>();
      const second = Promise.withResolvers<Response>();
      const room = {
        roomId: "new-room",
        name: "새 점검 방",
        memberBotIds: ["bot-alpha", "bot-beta"],
      };
      const other = { ...room, roomId: "other", name: "다른 방" };
      let posts = 0;
      let created = false;
      let refreshed = 0;
      let detailLoads = 0;
      vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
        const url = String(input);
        if (url.endsWith("/api/bots/rooms")) {
          if (init?.method === "POST") {
            posts++;
            return posts === 1 ? result.promise : second.promise;
          }
          if (created) refreshed++;
          return jsonResponse({ rooms: created ? [other, room] : [other] });
        }
        if (url.endsWith("/rooms/new-room")) {
          detailLoads++;
          return jsonResponse({ room });
        }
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
        const view = renderWithClient(<RouterProvider router={router} />);
        return { history, view };
      };
      try {
        const { history, view } = mount("/bots");
        fireEvent.click(await screen.findByTestId("open-create-room-btn"));
        fireEvent.change(await screen.findByTestId("room-create-name-input"), {
          target: { value: room.name },
        });
        fireEvent.click(screen.getByTestId("room-create-submit-btn"));
        await waitFor(() => expect(posts).toBe(1));
        if (scenario === "other room")
          await act(async () => {
            history.push("/bots?room=other");
          });
        if (scenario === "dismissed" || scenario === "reopened")
          fireEvent.click(screen.getByTestId("room-create-cancel-btn"));
        if (scenario === "device changed")
          act(() => {
            useConnectionStore.setState({ draftScope: { ...scope, deviceId: "two" } });
          });
        if (scenario !== "created") {
          await waitFor(() => expect(screen.queryByTestId("room-create-modal")).toBeNull());
          expect(screen.queryByTestId("room-create-submit-btn")).toBeNull();
        }
        if (scenario === "reopened") {
          fireEvent.click(screen.getByTestId("open-create-room-btn"));
          fireEvent.change(await screen.findByTestId("room-create-name-input"), {
            target: { value: other.name },
          });
          fireEvent.click(screen.getByTestId("room-create-submit-btn"));
          await waitFor(() => expect(posts).toBe(2));
        }
        await act(async () => {
          created = true;
          result.resolve(jsonResponse({ ok: true, room }));
        });
        if (scenario === "created") {
          await waitFor(() => expect(history.location.href).toBe("/bots?room=new-room"));
          await waitFor(() => expect(detailLoads).toBeGreaterThan(0));
          expect(await screen.findByRole("heading", { name: room.name })).toBeTruthy();
          view.unmount();
          mount(history.location.href);
          expect(await screen.findByRole("heading", { name: room.name })).toBeTruthy();
        } else {
          expect(history.location.href).toBe(
            scenario === "other room" ? "/bots?room=other" : "/bots",
          );
          if (scenario === "device changed") expect(refreshed).toBe(0);
          else await waitFor(() => expect(refreshed).toBeGreaterThan(0));
          expect(screen.queryByRole("heading", { name: room.name })).toBeNull();
          if (scenario === "other room") {
            expect(await screen.findByRole("heading", { name: other.name })).toBeTruthy();
          }
        }
        if (scenario === "reopened") {
          const submit = screen.getByTestId("room-create-submit-btn");
          expect(submit.hasAttribute("disabled")).toBe(true);
          fireEvent.click(submit);
          expect(posts).toBe(2);
          await act(async () => {
            second.resolve(jsonResponse({ ok: true, room: other }));
          });
          await waitFor(() => expect(history.location.href).toBe("/bots?room=other"));
        } else expect(posts).toBe(1);
      } finally {
        useConnectionStore.setState(prior);
      }
    },
  );
});
