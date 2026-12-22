import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BotRunSummaryRow } from "@/components/bots/bots-api";
import { StopAllDialog } from "@/components/shell/stop-all-dialog";
import { dispatchBotEvent } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { clearScopedComposerDraftStorage } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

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
              lastTickResult: routinePaused ? "paused" : "active",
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
        dispatchBotEvent({
          type: "bot.estop_changed",
          payload: { active: estopState, estopEpoch: 2, reason: "owner" },
          ts: new Date().toISOString(),
        });
        return jsonResponse({ estop: estopState, estopEpoch: 2 });
      }
      return jsonResponse({});
    });

    renderWithClient(
      <>
        <BotsPage />
        <StopAllDialog live={false} />
      </>,
    );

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

    const promptInput = within(threadView).getByTestId(
      "bot-run-prompt-input",
    ) as HTMLTextAreaElement;
    expect(promptInput.rows).toBe(1);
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

    fireEvent.change(promptInput, { target: { value: "Summarize today PR queue" } });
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
      expect(promptInput.value).toBe("");
    });

    expect(screen.queryByTestId("bot-inspector")).toBeNull();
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

    fireEvent.click(screen.getByTestId("estop-toggle-btn"));
    expect(estopState).toBe(false);
    fireEvent.click(await screen.findByTestId("ambient-estop-confirm"));
    await waitFor(() => {
      expect(screen.getByTestId("bots-status-bar").textContent).toContain("전체 정지 중");
    });

    fireEvent.change(screen.getByTestId("bot-run-prompt-input"), {
      target: { value: "Blocked during estop" },
    });
    expect((screen.getByTestId("bot-run-submit-btn") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("routine-toggle-rt-watch") as HTMLButtonElement).disabled).toBe(
      true,
    );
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
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);

    const runsList = await screen.findByTestId("bot-runs-list");
    expect(runsList.textContent).toContain("아직 대화 기록이 없습니다.");

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: "Run diagnostics" } });
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("bots-dispatch-error").textContent).toBe("Bot run rejected");
    });
    expect(promptInput.value).toBe("Run diagnostics");
  });

  it("returns focus to the error preview when a short error replaces the long one while the full error dialog is open", async () => {
    const longError = "게이트웨이에서 응답을 받을 수 없습니다. ".repeat(40).trim();
    const shortError = "Pause unavailable";
    let releasePause: (res: Response) => void = () => {};
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(function (this: Element) {
      return this.getAttribute("data-testid") === "bots-dispatch-error" &&
        (this.textContent ?? "").length > shortError.length
        ? 120
        : 0;
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const method = init?.method ?? "GET";
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (method === "PATCH" && path === "/api/bots/bot-err") {
        return new Promise<Response>((resolve) => {
          releasePause = resolve;
        });
      }
      if (method === "POST") {
        return jsonResponse({ error: { message: longError } }, 400);
      }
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
              botId: "bot-err",
              slug: "err",
              displayName: "Err Bot",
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
      if (method === "GET" && path === "/api/bots/bot-err/runs") {
        return jsonResponse({ runs: [] });
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);
    const promptInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: "/pause" } });
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
    fireEvent.change(promptInput, { target: { value: "long failure" } });
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));

    const more = await screen.findByTestId("bots-dispatch-error-more");
    more.focus();
    fireEvent.click(more);
    const dialog = await screen.findByTestId("bots-dispatch-error-dialog");
    expect((screen.getByTestId("bots-dispatch-error-text") as HTMLTextAreaElement).value).toBe(
      longError,
    );

    await act(async () => {
      releasePause(jsonResponse({ error: { message: shortError } }, 503));
    });
    await waitFor(() => {
      expect(screen.getByTestId("bots-dispatch-error").textContent).toBe(shortError);
    });
    expect(screen.queryByTestId("bots-dispatch-error-more")).toBeNull();
    expect(screen.getByTestId("bots-dispatch-error-dialog")).toBe(dialog);

    fireEvent.click(within(dialog).getByTestId("action-sheet-close-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("bots-dispatch-error-dialog")).toBeNull();
    });
    expect(document.activeElement).toBe(screen.getByTestId("bots-dispatch-error"));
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
      renderWithClient(<BotsPage />);
      const promptInput = (await screen.findByTestId(
        "bot-run-prompt-input",
      )) as HTMLTextAreaElement;
      fireEvent.change(promptInput, { target: { value: "revoked send" } });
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

  it("locks the session when the /runs fallback answers 401", async () => {
    const posts: string[] = [];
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
        return jsonResponse({ error: { code: "not_found", message: "Not found" } }, 404);
      }
      if (method === "POST" && path === "/api/bots/bot-revoked/runs") {
        return jsonResponse({ error: { code: "unauthorized", message: "Unauthorized" } }, 401);
      }
      return jsonResponse({});
    });
    const initialConnection = useConnectionStore.getState();
    useConnectionStore.setState({ auth: "ok" });
    try {
      renderWithClient(<BotsPage />);
      const promptInput = (await screen.findByTestId(
        "bot-run-prompt-input",
      )) as HTMLTextAreaElement;
      fireEvent.change(promptInput, { target: { value: "fallback send" } });
      fireEvent.click(screen.getByTestId("bot-run-submit-btn"));

      await waitFor(() => {
        expect(useConnectionStore.getState().auth).toBe("unauthorized");
      });
      expect(posts).toEqual(["/api/bots/bot-revoked/messages", "/api/bots/bot-revoked/runs"]);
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
      renderWithClient(<BotsPage />);
      const staleInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
      fireEvent.change(staleInput, { target: { value: "stale send" } });
      fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
      await waitFor(() => {
        expect(posts).toEqual(["/api/bots/bot-revoked/messages"]);
      });

      act(() => clearScopedComposerDraftStorage());
      await waitFor(() => {
        expect(screen.getByTestId("bot-run-prompt-input")).not.toBe(staleInput);
      });
      const freshInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
      fireEvent.change(freshInput, { target: { value: "new session draft" } });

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
      const currentInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
      expect(currentInput).toBe(freshInput);
      expect(currentInput.value).toBe("new session draft");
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
              lastTickResult: "paused",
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
});
