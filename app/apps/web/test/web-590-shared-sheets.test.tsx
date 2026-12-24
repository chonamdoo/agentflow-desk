import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotsPage } from "@/routes/bots";
import { renderWithClient } from "./utils";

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
});
