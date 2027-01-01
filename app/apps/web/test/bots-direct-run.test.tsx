import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotListOverview } from "@/components/bots/bot-list-overview";
import { useBotStateConfirmations } from "@/components/bots/bot-pause-dialog";
import type { BotRoomSummary, BotRosterItem } from "@/components/bots/bot-workspace";
import type { BotRunSummaryRow } from "@/components/bots/bots-api";
import { BotsUnifiedHeader } from "@/components/bots/bots-unified-header";
import { enPages } from "@/lib/i18n/messages/en-pages";
import { dispatchBotEvent } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { clearScopedComposerDraftStorage } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { readComposerText, setComposerText } from "./composer-test-helpers";
import { ClientWrapper, renderWithClient } from "./utils";

const HEX_A = "a".repeat(64);

const revokedBot = {
  botId: "bot-revoked",
  slug: "revoked",
  displayName: "Revoked",
  kind: "specialist",
  role: "QA Bot",
  soulSha256: HEX_A,
  autonomyLevel: 1,
  execTier: 1,
  policyEpoch: 1,
  state: "active",
};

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

describe("BotsPage Direct Execution & Routine Toggle", () => {
  it("submits direct prompts to POST /api/bots/:id/runs, renders bot-runs-list, toggles routines via PATCH, and disables controls on E-Stop", async () => {
    let estopState = false;
    let routinePaused = true;
    const runs: BotRunSummaryRow[] = [
      {
        runId: "run-existing-1",
        botId: "bot-alpha",
        state: "done",
        prompt: "Check overnight alerts",
        summary: "No critical alerts found.",
        createdAt: 1000,
        updatedAt: 2000,
      },
    ];

    const calls: Array<{ method: string; path: string; body?: unknown }> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      const parsedBody =
        typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      const path = new URL(url, "http://127.0.0.1:4317").pathname;
      calls.push({ method, path, body: parsedBody });

      if (method === "GET" && path === "/api/bots/status") {
        return jsonResponse({
          estop: estopState,
          estopEpoch: 1,
          runDriverRunning: true,
          classBEnabled: true,
        });
      }
      if (method === "GET" && path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-alpha",
              slug: "alpha-ops",
              displayName: "Alpha Ops",
              kind: "specialist",
              role: "Operations Assistant",
              soulSha256: HEX_A,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (method === "GET" && path === "/api/af/state") {
        return jsonResponse({
          projects: [{ id: "proj-1", name: "agentflow-desk", path: "/repos/desk" }],
        });
      }
      if (method === "GET" && path === "/api/bots/bot-alpha") {
        return jsonResponse({
          bot: {
            botId: "bot-alpha",
            slug: "alpha-ops",
            displayName: "Alpha Ops",
            kind: "specialist",
            role: "Operations Assistant",
            soulSha256: HEX_A,
            autonomyLevel: 1,
            execTier: 1,
            policyEpoch: 1,
            state: "active",
          },
          routines: [
            {
              routineId: "rt-watch",
              triggerKind: "watch",
              state: routinePaused ? "paused" : "active",
            },
          ],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      if (method === "GET" && path === "/api/bots/bot-alpha/runs") {
        return jsonResponse({ runs });
      }
      if (method === "POST" && path === "/api/bots/bot-alpha/runs") {
        const body = parsedBody as { prompt: string; projectId?: string };
        const created: BotRunSummaryRow = {
          runId: "run-direct-2",
          botId: "bot-alpha",
          state: "done",
          prompt: body.prompt,
          summary: body.projectId ? `Executed for ${body.projectId}` : "Executed directly",
          createdAt: 3000,
          updatedAt: 3100,
        };
        runs.unshift(created);
        return jsonResponse({ run: created }, 201);
      }
      if (method === "PATCH" && path === "/api/bots/bot-alpha/routines/rt-watch") {
        const body = parsedBody as { paused: boolean };
        routinePaused = body.paused;
        return jsonResponse({
          routineId: "rt-watch",
          state: routinePaused ? "paused" : "active",
          paused: routinePaused,
        });
      }
      if (method === "POST" && path === "/api/bots/estop") {
        const body = parsedBody as { active: boolean };
        estopState = body.active;
        return jsonResponse({ estop: estopState, estopEpoch: 2 });
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage routeBotId="bot-alpha" />);

    const threadView = await screen.findByTestId("bot-thread-view");
    expect(within(threadView).getByTestId("bot-run-form")).toBeTruthy();
    expect(within(threadView).queryByTestId("bot-run-project-select")).toBeNull();
    expect(within(threadView).queryByTestId("bot-start-coding-panel")).toBeNull();
    expect(within(threadView).queryByRole("button", { name: "af 코딩 세션 시작" })).toBeNull();

    const runsList = await within(threadView).findByTestId("bot-runs-list");
    await waitFor(() => {
      expect(runsList.textContent).toContain("Check overnight alerts");
      expect(runsList.textContent).toContain("No critical alerts found.");
    });

    const promptInput = within(threadView).getByTestId("bot-run-prompt-input");
    expect(promptInput.getAttribute("aria-multiline")).toBe("true");
    expect(promptInput.getAttribute("role")).toBe("combobox");
    expect(promptInput.classList.contains("message-body")).toBe(true);
    expect(promptInput.parentElement?.classList.contains("relative")).toBe(true);
    expect(promptInput.parentElement?.classList.contains("w-full")).toBe(true);
    const composerFrame = promptInput.closest("fieldset");
    expect(composerFrame?.classList.contains("message-box")).toBe(true);
    expect(composerFrame?.getAttribute("aria-label")).toContain("Alpha Ops");
    expect(composerFrame?.closest("form")).toBe(within(threadView).getByTestId("bot-run-form"));
    const composerToolbar = composerFrame?.querySelector(":scope > .message-tools");
    expect(composerToolbar).toBeTruthy();
    expect(composerToolbar?.compareDocumentPosition(promptInput)).toBe(
      Node.DOCUMENT_POSITION_PRECEDING,
    );
    const submitBtn = within(threadView).getByTestId("bot-run-submit-btn") as HTMLButtonElement;
    expect(submitBtn.type).toBe("submit");
    expect(submitBtn.hasAttribute("data-composer-submit")).toBe(true);
    expect(submitBtn.getAttribute("aria-label")).toBe("보내기");
    expect(submitBtn.closest(".message-tools")).toBe(composerToolbar);
    expect(
      within(composerToolbar as HTMLElement)
        .getByTestId("bot-attach-btn")
        .classList.contains("message-attach"),
    ).toBe(true);
    expect(submitBtn.disabled).toBe(true);

    setComposerText(promptInput, "Summarize today PR queue");
    expect(submitBtn.disabled).toBe(false);
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots/bot-alpha/runs" &&
            (c.body as { prompt?: string })?.prompt === "Summarize today PR queue",
        ),
      ).toBe(true);
      expect(screen.getByTestId("bot-runs-list").textContent).toContain("Summarize today PR queue");
      expect(screen.getByTestId("bot-runs-list").textContent).toContain("Executed directly");
      expect(readComposerText(promptInput)).toBe("");
    });

    expect(screen.queryByTestId("bot-inspector")).toBeNull();
    fireEvent.keyDown(screen.getByTestId("ambient-actions"), { key: "Enter" });
    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    const inspector = screen.getByTestId("bot-inspector");
    const routinesDisclosure = within(inspector).getByTestId("inspector-disclosure-routines");
    fireEvent.click(routinesDisclosure.querySelector("summary") as HTMLElement);

    const toggleBtn = await screen.findByTestId("routine-toggle-rt-watch");
    expect(toggleBtn.textContent).toBe("다시 켜기");
    fireEvent.click(toggleBtn);

    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "PATCH" &&
            c.path === "/api/bots/bot-alpha/routines/rt-watch" &&
            (c.body as { paused?: boolean })?.paused === false,
        ),
      ).toBe(true);
      expect(screen.getByTestId("routine-toggle-rt-watch").textContent).toBe("멈춤");
    });

    fireEvent.click(screen.getByTestId("routine-toggle-rt-watch"));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "PATCH" &&
            c.path === "/api/bots/bot-alpha/routines/rt-watch" &&
            (c.body as { paused?: boolean })?.paused === true,
        ),
      ).toBe(true);
      expect(screen.getByTestId("routine-toggle-rt-watch").textContent).toBe("다시 켜기");
    });

    expect(screen.queryByTestId("bots-status-bar")).toBeNull();
    expect(screen.queryByTestId("estop-toggle-btn")).toBeNull();
  });

  it("renders empty state in bot-runs-list and keeps prompt when direct run request fails", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      const path = new URL(url, "http://127.0.0.1:4317").pathname;

      if (method === "GET" && path === "/api/bots/status") {
        return jsonResponse({
          estop: false,
          estopEpoch: 1,
          runDriverRunning: true,
          classBEnabled: true,
        });
      }
      if (method === "GET" && path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-beta",
              slug: "beta-ops",
              displayName: "Beta Ops",
              kind: "specialist",
              role: "QA Bot",
              soulSha256: HEX_A,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (method === "GET" && path === "/api/bots/bot-beta") {
        return jsonResponse({
          bot: {
            botId: "bot-beta",
            slug: "beta-ops",
            displayName: "Beta Ops",
            kind: "specialist",
            role: "QA Bot",
            soulSha256: HEX_A,
            autonomyLevel: 1,
            execTier: 1,
            policyEpoch: 1,
            state: "active",
          },
          routines: [],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      if (method === "GET" && path === "/api/bots/bot-beta/runs") {
        return jsonResponse({ runs: [] });
      }
      if (method === "POST" && path === "/api/bots/bot-beta/runs") {
        return jsonResponse({ error: { message: "Bot run rejected" } }, 400);
      }
      if (method === "POST" && path === "/api/bots/estop") {
        return jsonResponse({ error: { message: "Stop failed" } }, 500);
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage routeBotId="bot-beta" />);

    const runsList = await screen.findByTestId("bot-runs-list");
    expect(runsList.textContent).toContain("아직 대화 기록이 없습니다.");

    const promptInput = screen.getByTestId("bot-run-prompt-input");
    setComposerText(promptInput, "Run diagnostics");
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("bots-dispatch-error").textContent).toBe("Bot run rejected");
    });
    expect(readComposerText(promptInput)).toBe("Run diagnostics");

    const shownError = () => screen.getByTestId("bots-dispatch-error").textContent;
    expect(screen.queryByTestId("bots-status-bar")).toBeNull();
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
    await waitFor(() => expect(shownError()).toBe("Bot run rejected"));
  });

  it("locks the session instead of falling back when the 1:1 send answers 401", async () => {
    const posts: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const method = init?.method ?? "GET";
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (method === "POST") posts.push(path);
      if (method === "GET" && path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-revoked",
              slug: "revoked",
              displayName: "Revoked",
              kind: "specialist",
              role: "QA Bot",
              soulSha256: HEX_A,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (method === "GET" && path === "/api/bots/bot-revoked/runs") {
        return jsonResponse({ runs: [] });
      }
      if (method === "POST" && path === "/api/bots/bot-revoked/messages") {
        return jsonResponse({ error: { code: "unauthorized", message: "Unauthorized" } }, 401);
      }
      return jsonResponse({});
    });
    const initialConnection = useConnectionStore.getState();
    useConnectionStore.setState({ auth: "ok" });
    try {
      renderWithClient(<BotsPage routeBotId="bot-revoked" />);
      const promptInput = await screen.findByTestId("bot-run-prompt-input");
      setComposerText(promptInput, "revoked send");
      fireEvent.click(screen.getByTestId("bot-run-submit-btn"));

      await waitFor(() => {
        expect(useConnectionStore.getState().auth).toBe("unauthorized");
      });
      expect(posts).toEqual(["/api/bots/bot-revoked/messages"]);
      expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
    } finally {
      useConnectionStore.setState(initialConnection, true);
    }
  });

  it("ignores a 401 that arrives after the session changed and keeps the new draft", async () => {
    const posts: string[] = [];
    const delayed = Promise.withResolvers<Response>();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const method = init?.method ?? "GET";
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (method === "POST") posts.push(path);
      if (method === "GET" && path === "/api/bots") {
        return jsonResponse({ bots: [revokedBot] });
      }
      if (method === "GET" && path === "/api/bots/bot-revoked/runs") {
        return jsonResponse({ runs: [] });
      }
      if (method === "POST" && path === "/api/bots/bot-revoked/messages") {
        return delayed.promise;
      }
      return jsonResponse({});
    });
    const initialConnection = useConnectionStore.getState();
    useConnectionStore.setState({ auth: "ok" });
    try {
      renderWithClient(<BotsPage routeBotId="bot-revoked" />);
      const staleInput = await screen.findByTestId("bot-run-prompt-input");
      setComposerText(staleInput, "stale send");
      fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
      await waitFor(() => {
        expect(posts).toEqual(["/api/bots/bot-revoked/messages"]);
      });

      act(() => clearScopedComposerDraftStorage());
      await waitFor(() => {
        expect(screen.getByTestId("bot-run-prompt-input")).not.toBe(staleInput);
      });
      const freshInput = screen.getByTestId("bot-run-prompt-input");
      setComposerText(freshInput, "new session draft");

      const staleResponse = jsonResponse(
        { error: { code: "unauthorized", message: "Unauthorized" } },
        401,
      );
      const staleBody = vi.spyOn(staleResponse, "json");
      await act(async () => {
        delayed.resolve(staleResponse);
        await delayed.promise;
      });
      await waitFor(() => expect(staleBody).toHaveBeenCalled());
      await act(async () => {
        await staleBody.mock.results[0]?.value;
        await new Promise((resolve) => setTimeout(resolve, 0));
      });

      expect(useConnectionStore.getState().auth).toBe("ok");
      const currentInput = screen.getByTestId("bot-run-prompt-input");
      expect(currentInput).toBe(freshInput);
      expect(readComposerText(currentInput)).toBe("new session draft");
      expect(posts).toEqual(["/api/bots/bot-revoked/messages"]);
    } finally {
      useConnectionStore.setState(initialConnection, true);
    }
  });

  it("ignores stale pre-commit hydration responses so newly installed pack bot selection is never reverted", async () => {
    const pack: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: "research_watch",
      packVersion: 1,
      title: "Research & Watch Bot",
      summary: "Monitors allowlisted feeds.",
      category: "research_watch",
      domain: "research",
      executionProfile: "standard",
      instructionsMd: "Monitor feeds.",
      setupNoteMd: "Connect feeds.",
      sampleOutputMd: "# Brief",
      skills: [],
      routines: [
        {
          routineId: "daily_watch",
          title: "Daily Watch",
          triggerKind: "watch",
          promptMd: "Summarize deltas.",
          paused: true,
          authorityCeiling: 1,
        },
      ],
      connectorSlots: [],
      requestedCapabilities: [],
      deliverables: [],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const existingBot = {
      botId: "bot-coding",
      slug: "coding-coordinator",
      displayName: "Coding Coordinator Bot",
      kind: "specialist",
      role: "Coding Coordinator",
      soulSha256: HEX_A,
      autonomyLevel: 0,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };
    const installedBot = {
      botId: "bot-research",
      slug: "research-watch",
      displayName: "Research & Watch Bot",
      kind: "specialist",
      role: "Research Watch",
      soulSha256: HEX_A,
      autonomyLevel: 0,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };

    let releaseStaleGetBots: (() => void) | null = null;
    let getBotsCallCount = 0;
    let committed = false;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({
          estop: false,
          estopEpoch: 1,
          runDriverRunning: true,
          classBEnabled: true,
        });
      }
      if (path === "/api/bots") {
        getBotsCallCount += 1;
        if (getBotsCallCount === 2) {
          await new Promise<void>((resolve) => {
            releaseStaleGetBots = resolve;
          });
          return jsonResponse({ bots: [existingBot] });
        }
        return jsonResponse({ bots: committed ? [existingBot, installedBot] : [existingBot] });
      }
      if (path === "/api/bots/packs") {
        return jsonResponse({ packs: [pack] });
      }
      if (path === "/api/bots/packs/preview") {
        return jsonResponse({
          intentId: "intent-rw-race",
          ownerId: "local-human",
          format: "native_recipe_v2",
          importerVersion: 1,
          bundleSha256: HEX_A,
          previewSha256: HEX_A,
          packSha256: HEX_A,
          pack,
          hasBlockers: false,
          findings: [],
          lossReport: {
            droppedKeys: [],
            droppedMultiAgentTopology: false,
            droppedRooms: [],
            droppedChiefOfStaff: false,
            droppedRequiredApps: [],
            splitAgentPreviews: [],
          },
          expiresAt: Date.now() + 600_000,
          forced: {
            autonomyLevel: 0,
            providerBinding: null,
            enabledCapabilities: [],
            routinesPaused: true,
            scriptsInert: true,
          },
        });
      }
      if (path === "/api/bots/packs/install-approvals") {
        return jsonResponse({ approval: { approvalId: "appr-rw-race" } }, 201);
      }
      if (path === "/api/bots/packs/install-approvals/appr-rw-race/approve") {
        return jsonResponse({ approved: true, approvalId: "appr-rw-race" });
      }
      if (path === "/api/bots/packs/commit") {
        committed = true;
        return jsonResponse({
          status: "created",
          intentId: "intent-rw-race",
          botId: "bot-research",
        });
      }
      if (path === "/api/bots/bot-research") {
        return jsonResponse({
          bot: installedBot,
          routines: [
            {
              routineId: "daily_watch",
              triggerKind: "watch",
              state: "paused",
            },
          ],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      if (path === "/api/bots/bot-research/runs") {
        return jsonResponse({ runs: [] });
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);

    const installBtn = await screen.findByTestId("install-pack-btn-research_watch");
    fireEvent.click(installBtn);

    const modal = await screen.findByTestId("bot-pack-installer-modal");
    fireEvent.click(within(modal).getByRole("checkbox"));

    act(() => {
      dispatchBotEvent({
        type: "bot.approval_created",
        payload: {
          approvalId: "appr-rw-race",
          botId: "bot-coding",
          runId: "run-pre",
          actionClass: "send",
          policyEpoch: 1,
          expiresAt: "2026-11-26T00:00:00.000Z",
        },
        ts: "2026-11-25T15:00:00.000Z",
      });
    });

    await waitFor(() => {
      expect(releaseStaleGetBots).not.toBeNull();
    });

    fireEvent.click(within(modal).getByRole("button", { name: "안전 모드로 추가" }));

    const threadView = await screen.findByTestId("bot-thread-view");
    await waitFor(() => {
      expect(
        within(threadView).getByRole("heading", { name: "Research & Watch Bot" }),
      ).toBeTruthy();
    });

    await act(async () => {
      releaseStaleGetBots?.();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(
      within(screen.getByTestId("bot-thread-view")).getByRole("heading", {
        name: "Research & Watch Bot",
      }),
    ).toBeTruthy();
  });

  it("disables direct send, routine toggle, and bot resume when global E-Stop is already active", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({
          estop: true,
          estopEpoch: 3,
          runDriverRunning: false,
          classBEnabled: true,
        });
      }
      if (path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-alpha",
              slug: "alpha",
              displayName: "Alpha Bot",
              kind: "specialist",
              role: "QA",
              soulSha256: HEX_A,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "paused",
            },
          ],
        });
      }
      if (path === "/api/bots/bot-alpha") {
        return jsonResponse({
          bot: {
            botId: "bot-alpha",
            slug: "alpha",
            displayName: "Alpha Bot",
            kind: "specialist",
            role: "QA",
            soulSha256: HEX_A,
            autonomyLevel: 1,
            execTier: 1,
            policyEpoch: 1,
            state: "paused",
          },
          routines: [{ routineId: "rt-watch", title: "Watch", triggerKind: "watch", paused: true }],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      if (path === "/api/bots/bot-alpha/runs") return jsonResponse({ runs: [] });
      return jsonResponse({});
    });

    renderWithClient(<BotsPage routeBotId="bot-alpha" />);
    const submitBtn = (await screen.findByTestId("bot-run-submit-btn")) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);
    const estopBtn = (await screen.findByTestId("estop-toggle-btn")) as HTMLButtonElement;
    expect(estopBtn.disabled).toBe(false);
    expect(estopBtn.textContent).toBe("전체 봇 다시 켜기");

    fireEvent.keyDown(screen.getByTestId("ambient-actions"), { key: "Enter" });
    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    const resumeBtn = (await screen.findByTestId(
      "inspector-toggle-bot-state",
    )) as HTMLButtonElement;
    expect(resumeBtn.disabled).toBe(true);
    const routinesDisclosure = screen.getByTestId("inspector-disclosure-routines");
    fireEvent.click(routinesDisclosure.querySelector("summary") as HTMLElement);
    const routineToggle = (await screen.findByTestId(
      "routine-toggle-rt-watch",
    )) as HTMLButtonElement;
    expect(routineToggle.disabled).toBe(true);
  });
});

function makeMenuBot(
  id: string,
  name: string,
  status: BotRosterItem["status"] = "idle",
): BotRosterItem {
  return {
    botId: id,
    name,
    role: "테스트 역할",
    isPrimary: false,
    status,
    autonomyLevel: 1,
    soulSha256: HEX_A,
    modelLabel: "default",
    harnessLabel: "claude-code",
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
}

function ListControlHarness({
  bots,
  rooms = [],
  viewOnly = false,
  estopActive = false,
  selectedBotId,
  onToggleBotState,
  onDeleteBot,
  onOpenBotSettings,
  onAutonomyChange,
}: {
  bots: readonly BotRosterItem[];
  rooms?: readonly BotRoomSummary[];
  viewOnly?: boolean;
  estopActive?: boolean;
  selectedBotId?: string;
  onToggleBotState: (botId: string, nextState: "active" | "paused") => void;
  onDeleteBot: (botId: string) => void;
  onOpenBotSettings: (botId: string) => void;
  onAutonomyChange: (botId: string, level: 0 | 1 | 2) => void;
}) {
  const { requestPause, requestArchive, confirmDialog } = useBotStateConfirmations(
    (id) => bots.find((item) => item.botId === id)?.name,
    {
      pause: (id) => onToggleBotState(id, "paused"),
      archive: (id) => onDeleteBot(id),
    },
  );
  return (
    <div data-testid="harness-root">
      <BotListOverview
        isPhone={false}
        bots={bots}
        rooms={rooms}
        needsYouCards={[]}
        loading={false}
        loadError={null}
        estopActive={estopActive}
        viewOnly={viewOnly}
        selectedBotId={selectedBotId}
        onRetry={vi.fn()}
        onSelectBot={vi.fn()}
        onSelectRoom={vi.fn()}
        onOpenCreateBot={vi.fn()}
        onOpenBotSettings={onOpenBotSettings}
        onAutonomyChange={onAutonomyChange}
        onToggleBotState={onToggleBotState}
        onRequestPauseBot={requestPause}
        onRequestArchiveBot={requestArchive}
      />
      {confirmDialog}
    </div>
  );
}

describe("individual bot controls", () => {
  afterEach(() => {
    act(() => {
      useConnectionStore.setState({ viewOnly: false, auth: "ok", socket: "open" });
    });
  });

  it("opens row menu by context-click, keyboard, and button for the targeted bot only and requires confirmation", async () => {
    const bots = [
      makeMenuBot("bot-alpha", "아주 긴 이름을 가진 첫 번째 테스트 봇입니다"),
      makeMenuBot("bot-beta", "둘째 봇", "paused"),
    ];
    const rooms: BotRoomSummary[] = [
      { roomId: "room-1", name: "협업 그룹", memberCount: 2, activeChainStatus: "idle" },
    ];
    const onToggleBotState = vi.fn();
    const onDeleteBot = vi.fn();
    const onOpenBotSettings = vi.fn();

    renderWithClient(
      <ListControlHarness
        bots={bots}
        rooms={rooms}
        selectedBotId="bot-alpha"
        onToggleBotState={onToggleBotState}
        onDeleteBot={onDeleteBot}
        onOpenBotSettings={onOpenBotSettings}
        onAutonomyChange={vi.fn()}
      />,
    );

    expect(screen.getByTestId("bot-list-row-bot-alpha").getAttribute("aria-current")).toBe("page");
    expect(screen.getByTestId("bot-list-row-bot-beta").getAttribute("aria-current")).toBeNull();

    fireEvent.contextMenu(screen.getByTestId("bot-list-row-bot-beta"), {
      clientX: 80,
      clientY: 120,
    });
    const betaMenu = await screen.findByTestId("ds-context-menu");
    expect(
      within(betaMenu).getByRole("menuitem", { name: enPages["botMenu.resume"] }),
    ).toBeTruthy();
    fireEvent.click(within(betaMenu).getByRole("menuitem", { name: enPages["botMenu.settings"] }));
    expect(onOpenBotSettings).toHaveBeenCalledWith("bot-beta");

    fireEvent.keyDown(screen.getByTestId("bot-list-row-bot-alpha"), {
      key: "F10",
      shiftKey: true,
    });
    const alphaMenu = await screen.findByTestId("ds-context-menu");
    fireEvent.click(within(alphaMenu).getByRole("menuitem", { name: enPages["botMenu.pause"] }));

    const pauseDialog = await screen.findByTestId("bot-pause-dialog");
    expect(pauseDialog.textContent).toContain("아주 긴 이름을 가진 첫 번째 테스트 봇입니다");
    fireEvent.click(within(pauseDialog).getByTestId("bot-pause-cancel"));
    await waitFor(() => expect(screen.queryByTestId("bot-pause-dialog")).toBeNull());
    expect(onToggleBotState).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-alpha"));
    fireEvent.click(
      within(await screen.findByTestId("ds-context-menu")).getByRole("menuitem", {
        name: enPages["botMenu.delete"],
      }),
    );
    const archiveDialog = await screen.findByTestId("bot-archive-dialog");
    expect(archiveDialog.textContent).toContain("Archives");
    fireEvent.click(within(archiveDialog).getByTestId("bot-archive-cancel"));
    await waitFor(() => expect(screen.queryByTestId("bot-archive-dialog")).toBeNull());
    expect(onDeleteBot).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-alpha"));
    fireEvent.click(
      within(await screen.findByTestId("ds-context-menu")).getByRole("menuitem", {
        name: enPages["botMenu.delete"],
      }),
    );
    fireEvent.click(await screen.findByTestId("bot-archive-confirm"));
    await waitFor(() => {
      expect(onDeleteBot).toHaveBeenCalledWith("bot-alpha");
    });

    expect(screen.queryByTestId("bot-room-menu-btn-room-1")).toBeNull();
    fireEvent.contextMenu(screen.getByTestId("bot-room-row-room-1"));
    expect(screen.queryByTestId("ds-context-menu")).toBeNull();
  });

  it("disables mutating menu items on view-only devices and resume during global E-Stop", async () => {
    act(() => {
      useConnectionStore.setState({ viewOnly: true });
    });
    const { unmount } = renderWithClient(
      <ListControlHarness
        bots={[makeMenuBot("bot-alpha", "알파 봇")]}
        viewOnly
        onToggleBotState={vi.fn()}
        onDeleteBot={vi.fn()}
        onOpenBotSettings={vi.fn()}
        onAutonomyChange={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-alpha"));
    const menu = await screen.findByTestId("ds-context-menu");
    expect(
      (within(menu).getByRole("menuitem", { name: enPages["botMenu.pause"] }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (within(menu).getByRole("menuitem", { name: enPages["botMenu.delete"] }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (
        within(menu).getByRole("menuitem", {
          name: enPages["botMenu.settings"],
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
    unmount();

    act(() => {
      useConnectionStore.setState({ viewOnly: false });
    });
    renderWithClient(
      <ListControlHarness
        bots={[makeMenuBot("bot-paused", "멈춘 봇", "paused")]}
        estopActive
        onToggleBotState={vi.fn()}
        onDeleteBot={vi.fn()}
        onOpenBotSettings={vi.fn()}
        onAutonomyChange={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-paused"));
    const estopMenu = await screen.findByTestId("ds-context-menu");
    expect(
      (
        within(estopMenu).getByRole("menuitem", {
          name: enPages["botMenu.resume"],
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);
  });

  it("hides the legacy status more row when global E-Stop is inactive and shows recovery only when active", () => {
    const noopRef = { current: null };
    const { rerender } = renderWithClient(
      <BotsUnifiedHeader
        view="bot"
        botsCount={2}
        activeBot={makeMenuBot("bot-alpha", "알파 봇")}
        status={{ estop: false, runDriverRunning: true, classBEnabled: true }}
        lastDispatchedTicket={null}
        estopButton={null}
        statusMenuRef={vi.fn()}
        openCreateRoomTriggerRef={noopRef}
        onOpenCreateRoom={vi.fn()}
        onOpenCreateBot={vi.fn()}
        onBackToList={vi.fn()}
      />,
    );
    expect(screen.queryByTestId("bots-status-bar")).toBeNull();
    expect(screen.queryByLabelText("운영 상태 더보기")).toBeNull();

    rerender(
      <ClientWrapper>
        <BotsUnifiedHeader
          view="bot"
          botsCount={2}
          activeBot={makeMenuBot("bot-alpha", "알파 봇")}
          status={{ estop: true, runDriverRunning: false, classBEnabled: true }}
          lastDispatchedTicket={null}
          estopButton={
            <button type="button" data-testid="estop-toggle-btn">
              전체 봇 다시 켜기
            </button>
          }
          statusMenuRef={vi.fn()}
          openCreateRoomTriggerRef={noopRef}
          onOpenCreateRoom={vi.fn()}
          onOpenCreateBot={vi.fn()}
          onBackToList={vi.fn()}
        />
      </ClientWrapper>,
    );
    const bar = screen.getByTestId("bots-status-bar");
    expect(bar.textContent).toContain("전체 봇 멈춤 활성");
    expect(within(bar).getByTestId("estop-toggle-btn")).toBeTruthy();
  });
});
