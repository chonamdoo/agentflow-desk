import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotsPage } from "@/routes/bots";
import { renderWithClient } from "./utils";

const HEX_A = "a".repeat(64);
const HEX_B = "b".repeat(64);
const HEX_C = "c".repeat(64);

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeCodingCoordinatorPack(): ScenarioPackV1 {
  return {
    schema: "afdesk.scenario-pack",
    version: 1,
    packId: "coding_coordinator",
    packVersion: 1,
    title: "Coding Coordinator Bot",
    summary: "Coordinates coding tasks across registered AgentFlow projects.",
    category: "coding",
    domain: "custom",
    executionProfile: "af_delegate_only",
    instructionsMd: "Route coding tasks through af.",
    setupNoteMd: "Select an AgentFlow project.",
    sampleOutputMd: "# Coding Brief",
    skills: [],
    routines: [
      {
        routineId: "daily_triage",
        title: "Daily Triage",
        triggerKind: "watch",
        promptMd: "Check open runs.",
        paused: true,
        authorityCeiling: 1,
      },
    ],
    connectorSlots: [],
    requestedCapabilities: [],
    deliverables: [
      {
        deliverableId: "af_run_1",
        type: "af_run",
        required: true,
        signoffRequired: false,
      },
    ],
    pinnedLanEndpoints: [],
    autonomyLevel: 0,
    providerBinding: null,
    enabledCapabilities: [],
    execTier: 1,
  };
}

afterEach(() => {
  cleanup();
  globalThis.sessionStorage?.clear();
  vi.restoreAllMocks();
});

describe("BotsPage workspace visibility & launch UX", () => {
  it("uses non-flex outer scroll container with shrink-0 BotWorkspace and switches to bot thread after creation", async () => {
    let botsList: Array<Record<string, unknown>> = [];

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
        return jsonResponse({ bots: botsList });
      }
      if (method === "GET" && path === "/api/af/state") {
        return jsonResponse({
          projects: [
            { id: "proj-alpha", name: "alpha-repo", path: "/repos/alpha" },
            { id: "proj-beta", name: "beta-repo", path: "/repos/beta" },
          ],
        });
      }
      if (method === "POST" && path === "/api/bots") {
        const body = JSON.parse(String(init?.body ?? "{}")) as {
          displayName: string;
          slug: string;
          role: string;
        };
        const created = {
          botId: "bot-created-1",
          slug: body.slug,
          displayName: body.displayName,
          kind: "specialist",
          role: body.role,
          soulSha256: HEX_B,
          autonomyLevel: 0,
          execTier: 1,
          policyEpoch: 1,
          state: "active",
        };
        botsList = [created];
        return jsonResponse({ bot: created, warnings: [] }, 201);
      }
      if (method === "GET" && path === "/api/bots/bot-created-1") {
        return jsonResponse({
          bot: botsList[0],
          routines: [
            {
              routineId: "rt-1",
              triggerKind: "cron",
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
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);

    const content = screen.getByTestId("bots-content-scroll");
    expect(within(content).getByTestId("bots-roster-section")).toBeTruthy();
    expect(within(content).queryByTestId("bot-workspace")).toBeNull();
    expect(within(content).queryByTestId("open-create-bot-btn")).toBeNull();
    expect(screen.getByTestId("work-board-toggle")).toBeTruthy();
    expect(within(content).queryByTestId("work-board-toggle")).toBeNull();

    fireEvent.click(screen.getByTestId("open-create-bot-btn"));
    const dialog = screen.getByTestId("bot-create-modal");
    fireEvent.change(within(dialog).getByLabelText("Bot display name"), {
      target: { value: "Coding Helper" },
    });
    fireEvent.change(within(dialog).getByLabelText("Bot role"), {
      target: { value: "Code coordinator" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Bot" }));

    const threadView = await screen.findByTestId("bot-thread-view");
    expect(threadView.textContent).toContain("Coding Helper");
    expect(screen.getByTestId("bot-setup-guidance").textContent).toContain("매번 확인");

    fireEvent.click(screen.getByTestId("bot-guidance-permissions-btn"));
    expect(screen.getByTestId("inspector-panel-permissions")).toBeTruthy();

    expect(within(threadView).queryByTestId("bot-run-project-select")).toBeNull();
    expect(screen.queryByTestId("bot-start-coding-panel")).toBeNull();
    expect(screen.queryByTestId("bot-start-coding-btn")).toBeNull();
    expect(screen.queryByRole("button", { name: "af 코딩 세션 시작" })).toBeNull();
  });

  it("switches to bot-thread-view immediately after pack install commit and shows installed bot", async () => {
    const pack = makeCodingCoordinatorPack();
    let botsList: Array<Record<string, unknown>> = [];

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
        return jsonResponse({ bots: botsList });
      }
      if (path === "/api/bots/packs") {
        return jsonResponse({ packs: [pack] });
      }
      if (path === "/api/af/state") {
        return jsonResponse({
          projects: [{ id: "proj-core", name: "agentflow-core", path: "/repos/core" }],
        });
      }
      if (path === "/api/bots/packs/preview") {
        return jsonResponse({
          intentId: "intent-cc-1",
          ownerId: "local-human",
          format: "native_recipe_v2",
          importerVersion: 1,
          bundleSha256: HEX_A,
          previewSha256: HEX_B,
          packSha256: HEX_C,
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
        return jsonResponse({ approval: { approvalId: "appr-cc-1" } }, 201);
      }
      if (path === "/api/bots/packs/install-approvals/appr-cc-1/approve") {
        return jsonResponse({ approved: true, approvalId: "appr-cc-1" });
      }
      if (path === "/api/bots/packs/commit") {
        botsList = [
          {
            botId: "bot-coding-coord",
            slug: "coding-coordinator",
            displayName: "Coding Coordinator Bot",
            kind: "specialist",
            role: "Coding Coordinator",
            soulSha256: HEX_A,
            autonomyLevel: 0,
            execTier: 1,
            policyEpoch: 1,
            state: "active",
          },
        ];
        return jsonResponse({
          status: "created",
          intentId: "intent-cc-1",
          botId: "bot-coding-coord",
        });
      }
      if (path === "/api/bots/bot-coding-coord") {
        return jsonResponse({
          bot: botsList[0],
          routines: [
            {
              routineId: "daily_triage",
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
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);

    const installBtn = await screen.findByTestId("install-pack-btn-coding_coordinator");
    fireEvent.click(installBtn);

    const modal = await screen.findByTestId("bot-pack-installer-modal");
    fireEvent.click(within(modal).getByRole("checkbox"));
    fireEvent.click(within(modal).getByRole("button", { name: "안전 모드로 추가" }));

    const threadView = await screen.findByTestId("bot-thread-view");
    await waitFor(() => {
      expect(threadView.textContent).toContain("Coding Coordinator Bot");
    });

    expect(screen.getByTestId("bot-setup-guidance").textContent).toContain("매번 확인");
    fireEvent.click(screen.getByTestId("bot-guidance-routines-btn"));
    expect(screen.getByTestId("inspector-panel-routines")).toBeTruthy();

    expect(within(threadView).queryByTestId("bot-run-project-select")).toBeNull();
    expect(screen.queryByTestId("bot-start-coding-panel")).toBeNull();
    expect(screen.queryByRole("button", { name: "af 코딩 세션 시작" })).toBeNull();
  });

  it("shows one-stop onboarding steps in gallery, create modal, and new L1 bot with zero auto-submit on start chat", async () => {
    let botsList: Array<Record<string, unknown>> = [];
    let sendCalls = 0;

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
        return jsonResponse({ bots: botsList });
      }
      if (method === "GET" && path === "/api/bots/packs") {
        return jsonResponse({ packs: [makeCodingCoordinatorPack()] });
      }
      if (method === "GET" && path === "/api/af/state") {
        return jsonResponse({ projects: [] });
      }
      if (method === "GET" && path === "/api/connectors") {
        return jsonResponse({ connectors: [] });
      }
      if (method === "POST" && path === "/api/bots") {
        const body = JSON.parse(String(init?.body ?? "{}")) as {
          displayName: string;
          slug: string;
          role: string;
          autonomyLevel?: number;
        };
        const created = {
          botId: "bot-onboard-l1",
          slug: body.slug,
          displayName: body.displayName,
          kind: "specialist",
          role: body.role,
          soulSha256: HEX_B,
          autonomyLevel: body.autonomyLevel ?? 1,
          execTier: 1,
          policyEpoch: 1,
          state: "active",
        };
        botsList = [created];
        return jsonResponse({ bot: created, warnings: [] }, 201);
      }
      if (method === "GET" && path === "/api/bots/bot-onboard-l1") {
        return jsonResponse({
          bot: botsList[0],
          routines: [],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      if (method === "POST" && (path.endsWith("/messages") || path.endsWith("/runs"))) {
        sendCalls += 1;
        return jsonResponse({});
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage />);

    expect(await screen.findByTestId("bot-pack-onboarding-steps")).toBeTruthy();

    fireEvent.click(screen.getByTestId("open-create-bot-btn"));
    const dialog = screen.getByTestId("bot-create-modal");
    expect(within(dialog).getByTestId("bot-create-next-steps-hint").textContent).toContain(
      "Telegram · Slack · Gmail · 캘린더",
    );

    fireEvent.change(within(dialog).getByLabelText("Bot display name"), {
      target: { value: "Personal Assistant" },
    });
    fireEvent.change(within(dialog).getByLabelText("Bot role"), {
      target: { value: "Morning briefing assistant" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Bot" }));

    const guidance = await screen.findByTestId("bot-setup-guidance");
    expect(guidance.textContent).toContain("다음 단계로 비서 설정을 마치세요");
    expect(within(guidance).getByTestId("bot-onboarding-connect-btn")).toBeTruthy();
    expect(within(guidance).getByTestId("bot-guidance-routines-btn")).toBeTruthy();
    expect(within(guidance).getByTestId("bot-onboarding-start-chat-btn")).toBeTruthy();

    fireEvent.click(within(guidance).getByTestId("bot-guidance-routines-btn"));
    expect(screen.getByTestId("inspector-panel-routines")).toBeTruthy();
    expect(
      within(guidance).getByTestId("bot-onboarding-start-chat-btn").getAttribute("data-variant"),
    ).toBe("outline");

    fireEvent.click(within(guidance).getByTestId("bot-onboarding-connect-btn"));
    expect(screen.getByTestId("bot-connector-bindings")).toBeTruthy();

    fireEvent.click(within(guidance).getByTestId("bot-onboarding-start-chat-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("bot-setup-guidance")).toBeNull();
    });
    expect(sendCalls).toBe(0);
    expect(globalThis.sessionStorage.getItem("afdesk.bot-onboarding-dismissed")).toContain(
      "bot-onboard-l1",
    );
  });

  it("treats disconnected connectors as unconnected and disables start chat during estop while dismiss stays enabled", async () => {
    const bot = {
      botId: "bot-onboard-estop-1",
      slug: "estop-onboard",
      displayName: "Estop Helper",
      kind: "specialist",
      role: "Assistant",
      soulSha256: HEX_C,
      autonomyLevel: 0,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({
          estop: true,
          estopEpoch: 2,
          runDriverRunning: true,
          classBEnabled: true,
        });
      }
      if (path === "/api/bots") {
        return jsonResponse({ bots: [bot] });
      }
      if (path === "/api/connectors") {
        return jsonResponse({
          connectors: [
            {
              id: "conn-disconnected-1",
              kind: "slack",
              label: "Disconnected Slack",
              transportMode: "webhook",
              state: "disconnected",
              hasCredentials: false,
              credentialFingerprint: null,
              accountLabel: null,
              scopes: [],
              allowlist: { allowlistedSenders: [] },
              boundBotCount: 0,
              lastInboundAt: null,
              lastOutboundAt: null,
              lastError: null,
              updatedAt: "2026-12-27T00:00:00Z",
            },
          ],
        });
      }
      if (path === "/api/bots/bot-onboard-estop-1") {
        return jsonResponse({
          bot,
          routines: [],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage routeBotId="bot-onboard-estop-1" />);
    const guidance = await screen.findByTestId("bot-setup-guidance");
    expect(guidance.textContent).toContain("Telegram · Slack · Gmail · 캘린더");
    expect(guidance.textContent).not.toContain("연결 가능한 채널");
    expect(guidance.textContent).not.toContain("이 봇에 연결됨");

    const startChatBtn = within(guidance).getByTestId(
      "bot-onboarding-start-chat-btn",
    ) as HTMLButtonElement;
    expect(startChatBtn.disabled).toBe(true);
    expect(startChatBtn.getAttribute("data-variant")).toBe("outline");

    const dismissBtn = within(guidance).getByTestId(
      "bot-onboarding-dismiss-btn",
    ) as HTMLButtonElement;
    expect(dismissBtn.disabled).toBe(false);
    fireEvent.click(dismissBtn);
    await waitFor(() => {
      expect(screen.queryByTestId("bot-setup-guidance")).toBeNull();
    });
  });

  it("dismisses onboarding checklist card via close button and keeps it hidden on remount", async () => {
    const bot = {
      botId: "bot-dismiss-1",
      slug: "dismiss-bot",
      displayName: "Dismiss Helper",
      kind: "specialist",
      role: "Assistant",
      soulSha256: HEX_C,
      autonomyLevel: 0,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };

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
        return jsonResponse({ bots: [bot] });
      }
      if (path === "/api/bots/bot-dismiss-1") {
        return jsonResponse({
          bot,
          routines: [],
          guards: [],
          capabilities: [],
          memoryNotes: [],
          deliverables: [],
          vaultCredentialRefs: [],
          usageSummary: { tokens24h: 0, costUsd24h: 0 },
        });
      }
      return jsonResponse({});
    });

    const first = renderWithClient(<BotsPage routeBotId="bot-dismiss-1" />);
    const guidance = await screen.findByTestId("bot-setup-guidance");
    fireEvent.click(within(guidance).getByTestId("bot-onboarding-dismiss-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("bot-setup-guidance")).toBeNull();
    });
    first.unmount();

    renderWithClient(<BotsPage routeBotId="bot-dismiss-1" />);
    await screen.findByTestId("bot-thread-view");
    expect(screen.queryByTestId("bot-setup-guidance")).toBeNull();
  });
});
