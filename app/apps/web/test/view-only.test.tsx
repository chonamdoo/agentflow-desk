import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotCardItem, BotCardView } from "@/components/bots/bot-cards";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { patchBot, postBotMessage } from "@/components/bots/bots-api";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { VIEW_ONLY_CHANGE_REASON, VIEW_ONLY_SEND_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

const DEVICE = "This endpoint is not permitted for this mobile session.";
const BOT: BotRosterItem = {
  botId: "a",
  name: "a",
  role: "assistant",
  isPrimary: false,
  status: "thinking",
  autonomyLevel: 1,
  soulSha256: "b".repeat(64),
  modelLabel: "m",
  harnessLabel: "claude-code",
  currentRunId: "r",
  ephemeralSessions: [],
  computerState: "bot_control",
  memoryNotes: [],
  guards: [],
  capabilities: [],
  routines: [],
  deliverables: [],
  vaultCredentialRefs: [],
  usageSummary: { tokens24h: 0, costUsd24h: 0 },
};
const card: BotCardItem = {
  cardId: "c",
  approvalId: "p",
  kind: "approval",
  botId: "a",
  botName: "a",
  runId: "r",
  descriptor: { tool: "send:email", actionClass: "send", target: "x", recipientCount: 1 },
  payloadSha256: "a".repeat(64),
  policyEpoch: 4,
  expiresAt: "2026-11-24T23:00:00Z",
  actions: [
    { id: "a1", action: "approve", label: "Approve", variant: "primary" },
    { id: "a2", action: "deny", label: "Deny", variant: "danger" },
  ],
  source: "bot_approval",
};
const viewOnly = () => useConnectionStore.getState().viewOnly;

function refuse(path: string, status: number, code: string, message: string) {
  const response = new Response(JSON.stringify({ error: { code, message } }), { status });
  Object.defineProperty(response, "url", { value: `http://127.0.0.1:1${path}` });
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(response));
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useConnectionStore.setState({ viewOnly: false, socket: "connecting" });
});

describe("view-only device", () => {
  it("locks after a refused message and after a refused change, each with its reason", async () => {
    refuse("/api/bots/a/messages", 403, "forbidden", DEVICE);
    expect(await postBotMessage("a", { content: "x", clientMessageId: "1" })).toMatchObject({
      ok: false,
      error: VIEW_ONLY_SEND_REASON,
    });
    expect(viewOnly()).toBe(true);

    useConnectionStore.setState({ viewOnly: false });
    refuse("/api/bots/a", 403, "forbidden", DEVICE);
    expect(await patchBot("a", { state: "paused" })).toEqual({
      ok: false,
      error: VIEW_ONLY_CHANGE_REASON,
    });
    expect(viewOnly()).toBe(true);
  });

  it.each([
    ["another 403 code", "/api/bots/a", 403, "estop_active", DEVICE],
    ["another forbidden reason", "/api/bots/a", 403, "forbidden", "Local owner only."],
    ["another status", "/api/bots/a", 409, "forbidden", DEVICE],
    ["an action closed to every device", "/api/bots/packs/preview", 403, "forbidden", DEVICE],
  ])("does not lock after %s", async (_name, path, status, code, message) => {
    refuse(path, status, code, message);
    expect(await patchBot("a", { state: "paused" })).toMatchObject({ ok: false });
    expect(viewOnly()).toBe(false);
  });

  it("is cleared by a new connection and not by the end of the old one", () => {
    const { setSocket, setViewOnly } = useConnectionStore.getState();
    setSocket("open");
    setViewOnly();
    setSocket("open");
    setSocket("connecting");
    expect(viewOnly()).toBe(true);
    setSocket("open");
    expect(viewOnly()).toBe(false);
  });

  it("disables the stop button of a running answer and every approval action", () => {
    useConnectionStore.setState({ viewOnly: true });
    render(
      <BotWorkspace
        bots={[BOT]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        runBusy
        onDispatchTicket={() => {}}
        onToggleBotState={() => {}}
      />,
      {
        wrapper: ({ children }) => (
          <ClientProvider client={createMockClient()}>{children}</ClientProvider>
        ),
      },
    );
    expect(screen.getByTestId<HTMLButtonElement>("bot-run-stop-btn").disabled).toBe(true);
    cleanup();

    const onDispatchTicket = vi.fn();
    render(<BotCardView card={card} onDispatchTicket={onDispatchTicket} />);
    for (const name of ["Approve", "Deny"]) {
      const button = screen.getByRole<HTMLButtonElement>("button", { name });
      expect(button.disabled).toBe(true);
      button.click();
    }
    expect(onDispatchTicket).not.toHaveBeenCalled();
  });
});
