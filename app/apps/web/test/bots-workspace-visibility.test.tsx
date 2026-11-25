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
  vi.restoreAllMocks();
});

describe("BotsPage workspace visibility & launch UX", () => {
  it("uses non-flex outer scroll container with shrink-0 BotWorkspace and switches to bot thread after creation", async () => {
    const openSessionSpy = vi.fn();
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
      return jsonResponse({});
    });

    renderWithClient(<BotsPage onOpenProjectNewSession={openSessionSpy} />);

    const botsPage = screen.getByTestId("bots-page");
    expect(botsPage.className).toContain("h-full");
    expect(botsPage.className).toContain("overflow-y-auto");
    expect(botsPage.className).not.toContain("flex-col");

    const workspace = screen.getByTestId("bot-workspace");
    expect(workspace.className).toContain("shrink-0");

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
    expect(screen.getByTestId("bot-setup-guidance").textContent).toContain("안전 모드 추가");

    fireEvent.click(screen.getByTestId("bot-guidance-permissions-btn"));
    expect(screen.getByTestId("inspector-panel-permissions")).toBeTruthy();

    const codingPanel = screen.getByTestId("bot-start-coding-panel");
    const select = within(codingPanel).getByTestId("bot-start-coding-project-select");
    fireEvent.change(select, { target: { value: "proj-beta" } });
    fireEvent.click(within(codingPanel).getByTestId("bot-start-coding-btn"));
    expect(openSessionSpy).toHaveBeenCalledWith("proj-beta");
  });

  it("switches to bot-thread-view immediately after pack install commit and shows installed bot", async () => {
    const pack = makeCodingCoordinatorPack();
    const openSessionSpy = vi.fn();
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
      return jsonResponse({});
    });

    renderWithClient(<BotsPage onOpenProjectNewSession={openSessionSpy} />);

    const installBtn = await screen.findByTestId("install-pack-btn-coding_coordinator");
    fireEvent.click(installBtn);

    const modal = await screen.findByTestId("bot-pack-installer-modal");
    fireEvent.click(within(modal).getByRole("checkbox"));
    fireEvent.click(within(modal).getByRole("button", { name: "안전 모드로 추가" }));

    const threadView = await screen.findByTestId("bot-thread-view");
    await waitFor(() => {
      expect(threadView.textContent).toContain("Coding Coordinator Bot");
    });

    expect(screen.getByTestId("bot-setup-guidance").textContent).toContain("안전 모드 추가");
    fireEvent.click(screen.getByTestId("bot-guidance-routines-btn"));
    expect(screen.getByTestId("inspector-panel-routines")).toBeTruthy();

    fireEvent.click(screen.getByTestId("bot-start-coding-btn"));
    expect(openSessionSpy).toHaveBeenCalledWith("proj-core");
  });
});
