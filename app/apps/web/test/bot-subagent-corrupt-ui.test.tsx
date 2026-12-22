import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import {
  type BotApiSummaryRow,
  type BotDetailPayload,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
} from "@/components/bots/bots-api";
import { DiagnosticsDrawer } from "@/components/bots/diagnostics-drawer";
import { formatProviderAccountMutationError } from "@/components/settings/provider-accounts";
import { ApiRequestError, ClientProvider } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";

function ClientWrapper({ children }: { children: ReactNode }) {
  const [client] = useState(() => createMockClient());
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      }),
  );
  return (
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    </ClientProvider>
  );
}

const clientWrapper = ClientWrapper;

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-corrupt-ui",
    name: "진단 봇",
    role: "테스트 봇",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 0,
    soulSha256: "a".repeat(64),
    modelLabel: "default",
    harnessLabel: "codex",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

describe("corrupt subagentConfig UI state and owner-only botId errors", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("propagates subagentConfigStatus from summary and detail payloads", () => {
    const row: BotApiSummaryRow = {
      botId: "bot-1",
      slug: "bot-1",
      displayName: "봇 1",
      kind: "assistant",
      role: "assistant",
      autonomyLevel: 0,
      execTier: 0,
      policyEpoch: 1,
      state: "active",
      subagentConfigStatus: "corrupt",
    };
    const mapped = mapApiBotToRosterItem(row);
    expect(mapped.subagentConfigStatus).toBe("corrupt");

    const detail: BotDetailPayload = {
      bot: { ...row, subagentConfigStatus: "valid" },
      subagentConfigStatus: "corrupt",
    };
    const merged = mergeBotDetailIntoRosterItem(makeBot({ botId: "bot-1" }), detail);
    expect(merged.subagentConfigStatus).toBe("corrupt");
  });

  it("shows corrupt subagentConfig banner in BotWorkspace and status in DiagnosticsDrawer", () => {
    const corruptBot = makeBot({ subagentConfigStatus: "corrupt" });
    render(
      <BotWorkspace
        bots={[corruptBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onToggleRoutine={() => {}}
      />,
      { wrapper: clientWrapper },
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    const banner = screen.getByTestId("bot-subagent-config-corrupt-banner");
    expect(banner.textContent).toContain("서브에이전트 설정 손상");
    expect(screen.getByTestId("diagnostics-subagent-config-status").textContent).toBe(
      "corrupt (owner-only closed)",
    );
  });

  it("hides corrupt banner when subagentConfigStatus is valid or missing", () => {
    const healthyBot = makeBot({ subagentConfigStatus: "valid" });
    render(
      <BotWorkspace
        bots={[healthyBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onToggleRoutine={() => {}}
      />,
      { wrapper: clientWrapper },
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    expect(screen.queryByTestId("bot-subagent-config-corrupt-banner")).toBeNull();
    expect(screen.getByTestId("diagnostics-subagent-config-status").textContent).toBe("valid");

    render(<DiagnosticsDrawer bot={makeBot({ subagentConfigStatus: "missing" })} />);
    expect(screen.getAllByTestId("diagnostics-subagent-config-status")[1]?.textContent).toBe(
      "missing",
    );
  });

  it("parses error.botId in createFetcher and formats owner-only account mutation errors with botId", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          error: {
            code: "direct_api_owner_only_chat_required",
            message:
              "Direct API bots require ownerOnlyChat=true on all channel bindings (botId: bot-open)",
            botId: "bot-open",
          },
        }),
        {
          status: 403,
          headers: { "content-type": "application/json" },
        },
      ),
    );
    const fetcher = createFetcher("http://127.0.0.1:4318");

    let caught: unknown;
    try {
      await fetcher.post("/provider-accounts", { id: "acc-direct-new" });
    } catch (err) {
      caught = err;
    }

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(caught).toBeInstanceOf(ApiRequestError);
    const apiErr = caught as ApiRequestError;
    expect(apiErr.status).toBe(403);
    expect(apiErr.code).toBe("direct_api_owner_only_chat_required");
    expect(apiErr.botId).toBe("bot-open");
    expect(formatProviderAccountMutationError(apiErr, "fallback")).toContain("bot-open");

    const subErr = new ApiRequestError(403, "subscription_owner_only_required", "blocked", {
      botId: "bot-corrupt-1",
    });
    expect(formatProviderAccountMutationError(subErr, "fallback")).toContain("bot-corrupt-1");
  });
});
