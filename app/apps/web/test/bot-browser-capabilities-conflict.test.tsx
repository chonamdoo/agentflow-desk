import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { type BotDetailPayload, mergeBotDetailIntoRosterItem } from "@/components/bots/bots-api";
import * as channelsApi from "@/components/channels/channels-api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";
import { liveClient } from "./support/realtime";
import { renderWithClient } from "./utils";

const INITIAL_BOT: BotRosterItem = {
  botId: "bot-cap-1",
  name: "권한 충돌 봇",
  role: "문서 확인",
  isPrimary: true,
  status: "idle",
  autonomyLevel: 1,
  writeMode: "read_only",
  soulSha256: "a".repeat(64),
  modelLabel: "default",
  harnessLabel: "tier-0",
  ephemeralSessions: [],
  computerState: "idle",
  memoryNotes: [],
  guards: [],
  capabilities: [
    {
      capability: "project.read",
      scopeJson: '{"projectIds":["p1"]}',
      granted: true,
    },
  ],
  routines: [],
  deliverables: [],
  vaultCredentialRefs: [],
  usageSummary: { tokens24h: 0, costUsd24h: 0 },
};

const REFRESHED_DETAIL: BotDetailPayload = {
  bot: {
    botId: INITIAL_BOT.botId,
    slug: "cap-conflict-bot",
    displayName: INITIAL_BOT.name,
    kind: "specialist",
    role: INITIAL_BOT.role,
    state: "active",
    autonomyLevel: 1,
    execTier: 0,
    policyEpoch: 2,
  },
  capabilities: [
    { capability: "browser.read", scopeJson: '{"enabled":true}' },
    { capability: "project.read", scopeJson: '{"projectIds":["p2"]}' },
  ],
};

function Harness({
  onRefresh,
  initialBot = INITIAL_BOT,
  applyRefreshedDetail = true,
}: {
  onRefresh: () => void;
  initialBot?: BotRosterItem;
  applyRefreshedDetail?: boolean;
}) {
  const [bots, setBots] = useState<BotRosterItem[]>([initialBot]);
  return (
    <BotWorkspace
      bots={bots}
      rooms={[]}
      needsYouCards={[]}
      studios={[]}
      afProjects={[]}
      boardSnapshot={null}
      selectedBotId={initialBot.botId}
      onSelectBot={() => {}}
      selectedRoomId={null}
      onSelectRoom={() => {}}
      estopActive={false}
      onDispatchTicket={() => {}}
      onRefreshWorkspace={() => {
        onRefresh();
        if (!applyRefreshedDetail) return;
        setBots((prev) =>
          prev.map((bot) =>
            bot.botId === initialBot.botId
              ? mergeBotDetailIntoRosterItem(bot, REFRESHED_DETAIL)
              : bot,
          ),
        );
      }}
    />
  );
}

beforeEach(() => {
  useConnectionStore.setState({
    ...useConnectionStore.getInitialState(),
    auth: "ok",
    hostMode: "normal",
    checkingDrafts: false,
    viewOnly: false,
  });
  vi.spyOn(channelsApi, "fetchBotChannelBindings").mockResolvedValue({ bindings: [] });
  vi.spyOn(channelsApi, "fetchUnifiedConnectors").mockResolvedValue({
    connectors: [],
    gate: { blocked: false, code: null, hostMode: "normal", estop: false },
    mcpConnectors: [],
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useConnectionStore.setState(useConnectionStore.getInitialState());
});

describe("bot browser capability conflicts", () => {
  it("shows latest values without retrying after bot_capabilities_changed and keeps other scopes on retry", async () => {
    const patchBodies: Array<Record<string, unknown>> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const pathname = new URL(url, window.location.href).pathname;
      if (pathname === `/api/bots/${INITIAL_BOT.botId}` && init?.method === "PATCH") {
        patchBodies.push(JSON.parse(String(init.body)) as Record<string, unknown>);
        if (patchBodies.length === 1) {
          return new Response(
            JSON.stringify({
              error: {
                code: "bot_capabilities_changed",
                message:
                  "The capabilities of this bot changed after they were read. Reload the bot and try again.",
              },
            }),
            { status: 409, headers: { "content-type": "application/json" } },
          );
        }
        return new Response(JSON.stringify({ bot: REFRESHED_DETAIL.bot }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({}), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const onRefresh = vi.fn();
    renderWithClient(<Harness onRefresh={onRefresh} />, createMockClient(), { withRouter: true });

    fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));
    const readToggle = await screen.findByTestId("settings-browser-read-toggle");
    expect(readToggle.getAttribute("aria-pressed")).toBe("false");

    fireEvent.click(readToggle);

    const notice = await screen.findByText(
      /다른 화면에서 이 봇의 권한이 바뀌어 저장하지 않았어요\./,
    );
    expect(notice.closest('[role="alert"]')).not.toBeNull();
    await waitFor(() => {
      expect(readToggle.getAttribute("aria-pressed")).toBe("true");
    });
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(patchBodies).toHaveLength(1);
    expect(patchBodies[0]).toEqual({
      capabilities: [
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
        { capability: "browser.read", scopeJson: '{"enabled":true}' },
      ],
      expectedCapabilities: [{ capability: "project.read", scopeJson: '{"projectIds":["p1"]}' }],
    });

    fireEvent.click(readToggle);
    await waitFor(() => {
      expect(patchBodies).toHaveLength(2);
    });
    expect(patchBodies[1]).toEqual({
      capabilities: [{ capability: "project.read", scopeJson: '{"projectIds":["p2"]}' }],
      expectedCapabilities: [
        { capability: "browser.read", scopeJson: '{"enabled":true}' },
        { capability: "project.read", scopeJson: '{"projectIds":["p2"]}' },
      ],
    });
  });

  it("sends fixed switch scopes in capabilities and keeps allowedOrigins in expectedCapabilities", async () => {
    const readScopeWithOrigins = '{"enabled":true,"allowedOrigins":["https://example.com"]}';
    const interactScopeWithOrigins =
      '{"allowInteract":true,"allowedOrigins":["https://example.com"]}';
    const botWithOrigins: BotRosterItem = {
      ...INITIAL_BOT,
      capabilities: [
        { capability: "browser.interact", scopeJson: interactScopeWithOrigins, granted: true },
        { capability: "browser.read", scopeJson: readScopeWithOrigins, granted: true },
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}', granted: true },
      ],
    };
    const patchBodies: Array<Record<string, unknown>> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const pathname = new URL(url, window.location.href).pathname;
      if (pathname === `/api/bots/${INITIAL_BOT.botId}` && init?.method === "PATCH") {
        patchBodies.push(JSON.parse(String(init.body)) as Record<string, unknown>);
        return new Response(JSON.stringify({ bot: REFRESHED_DETAIL.bot }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({}), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const onRefresh = vi.fn();
    renderWithClient(
      <Harness onRefresh={onRefresh} initialBot={botWithOrigins} applyRefreshedDetail={false} />,
      createMockClient(),
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));
    const interactToggle = (await screen.findByTestId(
      "settings-browser-interact-toggle",
    )) as HTMLButtonElement;
    expect(interactToggle.getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(interactToggle);
    await waitFor(() => {
      expect(patchBodies).toHaveLength(1);
    });
    expect(patchBodies[0]).toEqual({
      capabilities: [
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
        { capability: "browser.read", scopeJson: '{"enabled":true}' },
      ],
      expectedCapabilities: [
        { capability: "browser.interact", scopeJson: interactScopeWithOrigins },
        { capability: "browser.read", scopeJson: readScopeWithOrigins },
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
      ],
    });

    await waitFor(() => {
      expect(interactToggle.getAttribute("aria-pressed")).toBe("false");
      expect(interactToggle.disabled).toBe(false);
    });
    fireEvent.click(interactToggle);
    await waitFor(() => {
      expect(patchBodies).toHaveLength(2);
    });
    expect(patchBodies[1]).toEqual({
      capabilities: [
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
        { capability: "browser.read", scopeJson: '{"enabled":true}' },
        { capability: "browser.interact", scopeJson: "{}" },
      ],
      expectedCapabilities: [
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
        { capability: "browser.read", scopeJson: readScopeWithOrigins },
      ],
    });
  });

  it("shows connectors changed on another screen without a reload", async () => {
    const answer = (label: string) => ({
      connectors: [
        {
          id: "c-1",
          kind: "slack",
          label,
          transportMode: "webhook",
          state: "connected",
          hasCredentials: true,
          credentialFingerprint: null,
          accountLabel: null,
          scopes: [],
          allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
          boundBotCount: 0,
          lastInboundAt: null,
          lastOutboundAt: null,
          lastError: null,
          updatedAt: "2026-12-25T10:00:00.000Z",
        } satisfies channelsApi.ExternalConnectorStatus,
      ],
      gate: { blocked: false, code: null, hostMode: "normal", estop: false } as const,
      mcpConnectors: [],
    });
    const list = vi.spyOn(channelsApi, "fetchUnifiedConnectors");
    list.mockResolvedValue(answer("처음 연결"));
    const { snapshot, client, push } = await liveClient();
    const { queryClient } = renderWithClient(<Harness onRefresh={() => {}} />, undefined, {
      withRouter: true,
    });
    const stopRealtime = startRealtime(client, queryClient);
    try {
      fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));
      const select = await screen.findByTestId("binding-connector-select");
      await waitFor(() => expect(select.textContent).toContain("처음 연결"));

      list.mockResolvedValue(answer("다른 화면에서 바꾼 연결"));
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 1,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "connector.upserted",
            payload: { id: "c-1", kind: "slack", state: "connected" },
          },
        ],
      });
      await waitFor(() => expect(select.textContent).toContain("다른 화면에서 바꾼 연결"));
    } finally {
      stopRealtime();
    }
  });
});
