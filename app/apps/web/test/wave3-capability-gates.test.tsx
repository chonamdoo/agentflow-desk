import type { Capabilities } from "@codeden/contracts";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotMemoryPanel } from "@/components/bots/bot-memory-panel";
import { PersonalActionsPanel } from "@/components/channels/personal-actions-panel";
import { QaLocalSessionsPanel } from "@/components/qa/qa-local-sessions-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function makeClientWithCapabilities(items: Capabilities["items"]) {
  const base = createMockClient();
  const baseSnap = base.getSnapshot.bind(base);
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await baseSnap();
      return {
        ...snap,
        capabilities: {
          schema: 1 as const,
          generatedAt: new Date().toISOString(),
          items,
        },
      };
    },
  };
}

describe("Wave 3 capability gates", () => {
  it("does NOT block general bots/*/memory reads when bots.memory_restore_review is unavailable", async () => {
    const client = makeClientWithCapabilities({
      "bots.memory_restore_review": { state: "unavailable", reason: "disabled" },
    });
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(JSON.stringify({ botId: "bot-1", notes: [], items: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );

    renderWithClient(<BotMemoryPanel botId="bot-1" />, client);
    await screen.findByTestId("bot-memory-empty");
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(String(fetchSpy.mock.calls[0]?.[0])).toContain("/api/bots/bot-1/memory");
  });

  it("blocks personal actions when personal_assist.action is absent", async () => {
    const client = makeClientWithCapabilities({});
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    renderWithClient(<PersonalActionsPanel />, client);
    await screen.findByTestId("personal-actions-unavailable");
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("disables QA browser creation when qa.headless_browser is unavailable", async () => {
    const base = makeClientWithCapabilities({
      "qa.headless_browser": { state: "unavailable", reason: "disabled" },
      "qa.mobile_tooling": { state: "available" },
      "qa.ios_simulator_input": { state: "unavailable", reason: "disabled" },
    });
    const client = {
      ...base,
      qa: {
        ...base.qa,
        listBrowserSessions: vi.fn(async () => ({
          browserAvailable: true,
          browserPath: "/usr/bin/chromium",
          sessions: [],
        })),
        listMobileDevices: vi.fn(async () => ({
          devices: [
            {
              platform: "ios" as const,
              deviceId: "sim-1",
              name: "iPhone",
              state: "Booted",
              canTouch: true,
            },
          ],
        })),
      },
    };

    renderWithClient(<QaLocalSessionsPanel projectId="proj-1" canMutate />, client);
    const btn = (await screen.findByTestId("qa-local-browser-create-btn")) as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
    const dev = await screen.findByTestId("qa-local-device-ios-sim-1");
    expect(dev.textContent).toContain("touch:blocked");
  });
});
