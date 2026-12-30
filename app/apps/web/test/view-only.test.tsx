import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { saveBotToneFile } from "@/components/bots/bot-c10-chat-api";
import { type BotCardItem, BotCardView } from "@/components/bots/bot-cards";
import { parseScheduleText } from "@/components/bots/bot-templates-api";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { patchBot, postBotMessage, postBotRoomMessage } from "@/components/bots/bots-api";
import { listSessionWorkItems } from "@/components/workbench/work-items-api";
import { ClientProvider } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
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

function refusal(path: string, status: number, code: string, message?: string) {
  const response = new Response(JSON.stringify({ error: { code, message } }), { status });
  Object.defineProperty(response, "url", { value: `http://127.0.0.1:1${path}` });
  return response;
}
function refuse(path: string, status: number, code: string, message?: string) {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(refusal(path, status, code, message)));
}
function holdRefusal(path: string) {
  let answer = () => {};
  vi.stubGlobal(
    "fetch",
    vi.fn(
      () =>
        new Promise<Response>((resolve) => {
          answer = () => resolve(refusal(path, 403, "forbidden", DEVICE));
        }),
    ),
  );
  return () => answer();
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useConnectionStore.setState({
    viewOnly: false,
    viewOnlyPeriod: 0,
    connectionPeriod: 0,
    socket: "connecting",
  });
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
    refuse("/api/bots/rooms/r/messages", 403, "forbidden", DEVICE);
    expect(await postBotRoomMessage("r", { content: "x", clientMessageId: "1" })).toMatchObject({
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

    useConnectionStore.setState({ viewOnly: false });
    refuse("/api/schedules/parse", 403, "forbidden", DEVICE);
    await expect(parseScheduleText("매일 9시 점검", 540)).rejects.toThrow(VIEW_ONLY_CHANGE_REASON);
    expect(viewOnly()).toBe(true);
  });

  it("locks after a refused to-do request and unlocks on the next connection", async () => {
    const { setSocket } = useConnectionStore.getState();
    setSocket("open");
    refuse("/api/sessions/s1/work-items", 403, "forbidden", DEVICE);
    await expect(listSessionWorkItems("s1")).rejects.toMatchObject({ status: 403 });
    expect(viewOnly()).toBe(true);
    setSocket("connecting");
    setSocket("open");
    expect(viewOnly()).toBe(false);
  });

  it.each([
    ["another 403 code", "/api/bots/a", 403, "estop_active", DEVICE],
    ["another forbidden reason", "/api/bots/a", 403, "forbidden", "Local owner only."],
    ["another status", "/api/bots/a", 409, "forbidden", DEVICE],
    ["an action closed to every device", "/api/bots/packs/preview", 403, "forbidden", DEVICE],
    ["a path that only starts like a bot path", "/api/bots-extra", 403, "forbidden", DEVICE],
    [
      "a path that only starts like a to-do path",
      "/api/sessions/s1/work-items-extra",
      403,
      "forbidden",
      DEVICE,
    ],
  ])("does not lock after %s", async (_name, path, status, code, message) => {
    refuse(path, status, code, message);
    expect(await patchBot("a", { state: "paused" })).toMatchObject({ ok: false });
    expect(viewOnly()).toBe(false);
  });

  it.each([
    ["with its message", "Read-only mobile sessions cannot modify bot result checklists."],
    ["without a message", undefined],
  ])("locks after readonly_forbidden %s on any path", async (_name, message) => {
    refuse("/api/bots/packs/preview", 403, "readonly_forbidden", message);
    expect(await patchBot("a", { state: "paused" })).toEqual({
      ok: false,
      error: VIEW_ONLY_CHANGE_REASON,
    });
    expect(viewOnly()).toBe(true);

    useConnectionStore.setState({ viewOnly: false });
    refuse("/api/projects/p/materials", 403, "readonly_forbidden", message);
    expect(await saveBotToneFile("a", { fileName: "tone.md", content: "x" })).toMatchObject({
      ok: false,
      error: VIEW_ONLY_CHANGE_REASON,
    });
    expect(viewOnly()).toBe(true);
  });

  it("is cleared by a new connection and not by the end of the old one", async () => {
    const { setSocket } = useConnectionStore.getState();
    setSocket("open");
    refuse("/api/bots/a", 403, "forbidden", DEVICE);
    await patchBot("a", { state: "paused" });
    setSocket("open");
    setSocket("connecting");
    expect(viewOnly()).toBe(true);
    setSocket("open");
    expect(viewOnly()).toBe(false);
  });

  it("stays locked when the refusal arrives before the first socket opens", async () => {
    refuse("/api/bots/a", 403, "forbidden", DEVICE);
    await patchBot("a", { state: "paused" });
    useConnectionStore.getState().setSocket("open");
    expect(viewOnly()).toBe(true);
  });

  it.each([
    ["after the new socket opened", true],
    ["while the new socket is opening", false],
  ])("does not lock for a request of the lost connection answered %s", async (_name, opened) => {
    const { setSocket } = useConnectionStore.getState();
    setSocket("open");
    const answer = holdRefusal("/api/bots/a/messages");
    const sent = postBotMessage("a", { content: "x", clientMessageId: "1" });
    setSocket("connecting");
    if (opened) setSocket("open");
    answer();
    expect(await sent).toMatchObject({ ok: false, error: VIEW_ONLY_SEND_REASON });
    expect(viewOnly()).toBe(false);
  });

  it("keeps a lock from a request sent while reconnecting", async () => {
    const { setSocket } = useConnectionStore.getState();
    setSocket("open");
    setSocket("connecting");
    refuse("/api/bots/a", 403, "forbidden", DEVICE);
    await patchBot("a", { state: "paused" });
    setSocket("open");
    expect(viewOnly()).toBe(true);
  });

  it("does not lock another host for a request of the previous one", async () => {
    const answer = holdRefusal("/api/bots/a/messages");
    const sent = postBotMessage("a", { content: "x", clientMessageId: "1" });
    useConnectionStore.getState().resetHostConnection();
    answer();
    await sent;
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

  it("latches viewOnly on 403 readonly_forbidden and readonly_scope within the same connection period", async () => {
    const onAuthLoss = vi.fn();
    useConnectionStore.getState().setSocket("open");
    const http = createFetcher("http://127.0.0.1:4318", { onAuthLoss });

    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({ error: { code: "readonly_forbidden", message: "read-only" } }),
            { status: 403, headers: { "content-type": "application/json" } },
          ),
      ),
    );
    await expect(http.raw("POST", "/sessions/s-1/archive")).rejects.toThrow("read-only");
    expect(useConnectionStore.getState().viewOnly).toBe(true);
    expect(onAuthLoss).toHaveBeenCalledWith(403, "readonly_forbidden");

    useConnectionStore.setState({ viewOnly: false });
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              error: {
                code: "readonly_scope",
                message: "Read-only sessions cannot start or send a new conversation.",
              },
            }),
            { status: 403, headers: { "content-type": "application/json" } },
          ),
      ),
    );
    await expect(
      http.raw("POST", "/projects/p-1/starter-issues/1/revalidate?forSend=true"),
    ).rejects.toThrow("Read-only sessions cannot start or send a new conversation.");
    expect(useConnectionStore.getState().viewOnly).toBe(true);
    expect(onAuthLoss).toHaveBeenCalledTimes(1);
  });

  it("ignores stale 403 readonly_forbidden responses after reconnect and skips other forbidden codes", async () => {
    const { setSocket } = useConnectionStore.getState();
    setSocket("open");
    const deferred = Promise.withResolvers<Response>();
    vi.stubGlobal(
      "fetch",
      vi.fn(() => deferred.promise),
    );
    const http = createFetcher("http://127.0.0.1:4318");
    const pending = http.raw("POST", "/sessions/s-1/archive");
    setSocket("connecting");
    setSocket("open");
    deferred.resolve(
      new Response(
        JSON.stringify({ error: { code: "readonly_forbidden", message: "read-only" } }),
        { status: 403, headers: { "content-type": "application/json" } },
      ),
    );
    await expect(pending).rejects.toThrow("read-only");
    expect(useConnectionStore.getState().viewOnly).toBe(false);

    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({ error: { code: "forbidden_origin", message: "origin denied" } }),
            { status: 403, headers: { "content-type": "application/json" } },
          ),
      ),
    );
    await expect(http.raw("POST", "/sessions/s-1/archive")).rejects.toThrow("origin denied");
    expect(useConnectionStore.getState().viewOnly).toBe(false);
  });

  it("latches viewOnly by default on mobile device refusals including uncategorized routes and phone send-execute", async () => {
    const onAuthLoss = vi.fn();
    useConnectionStore.getState().setSocket("open");
    const http = createFetcher("http://127.0.0.1:4318", { onAuthLoss });

    for (const [method, path] of [
      ["POST", "/prs/pr-1/merge"],
      ["POST", "/factory/kill-switch"],
      ["POST", "/host/resume"],
      ["PATCH", "/usage/settings"],
      ["POST", "/projects/clone"],
      ["POST", "/projects/empty"],
      ["POST", "/settings"],
      ["POST", "/sessions/s-1/archive"],
      ["POST", "/connectors/slack-1/send-execute"],
      ["POST", "/connectors/../projects/clone"],
      ["POST", "/recall/memories"],
    ] as const) {
      useConnectionStore.setState({ viewOnly: false });
      vi.stubGlobal(
        "fetch",
        vi.fn(
          async () =>
            new Response(JSON.stringify({ error: { code: "forbidden", message: DEVICE } }), {
              status: 403,
              headers: { "content-type": "application/json" },
            }),
        ),
      );
      await expect(http.raw(method, path)).rejects.toThrow(DEVICE);
      expect(useConnectionStore.getState().viewOnly, `${method} ${path}`).toBe(true);
    }
    expect(onAuthLoss).not.toHaveBeenCalled();
  });

  it("excludes paths that mobile:standard is also denied in auth.rs and non-mobile refusals", async () => {
    const onAuthLoss = vi.fn();
    useConnectionStore.getState().setSocket("open");
    const http = createFetcher("http://127.0.0.1:4318", { onAuthLoss });

    for (const [method, path, message] of [
      ["GET", "/qa-node/status", DEVICE],
      ["POST", "/network/devices", DEVICE],
      ["GET", "/secrets", DEVICE],
      ["POST", "/shutdown", DEVICE],
      ["GET", "/files/a", DEVICE],
      ["GET", "/agent-config", DEVICE],
      ["GET", "/sessions/s-1/agent-config/loaded", DEVICE],
      ["GET", "/directories", DEVICE],
      ["GET", "/fs/tree", DEVICE],
      ["GET", "/skills/sync/trust-key", DEVICE],
      ["POST", "/bots/backups", DEVICE],
      ["GET", "/studios/backup", DEVICE],
      ["GET", "/lsp/status", DEVICE],
      ["GET", "/updates/deployment", DEVICE],
      ["POST", "/providers/claude/update", DEVICE],
      ["GET", "/webhooks/w-1", DEVICE],
      ["GET", "/provider-accounts/active-env", DEVICE],
      ["GET", "/provider-accounts/p-1/impact", DEVICE],
      ["POST", "/provider-accounts", DEVICE],
      ["POST", "/qa-evidence", DEVICE],
      ["POST", "/channels/pairings", DEVICE],
      ["POST", "/connectors/slack-1", DEVICE],
      ["POST", "/connectors/slack-1/send-execute/", DEVICE],
      ["POST", "/channels/connectors", DEVICE],
      ["POST", "/channels/tickets", DEVICE],
      ["POST", "/channels/inbound", DEVICE],
      ["POST", "/mcp-marketplace", DEVICE],
      ["POST", "/bots/import", DEVICE],
      ["POST", "/bots/packs/preview", DEVICE],
      ["POST", "/bots/templates", DEVICE],
      ["POST", "/sessions/../network/mobile-pair", DEVICE],
      ["POST", "/sessions/s-1/archive", "Local owner only."],
      ["POST", "/projects/empty", "This endpoint is not permitted for a qa:node session."],
    ] as const) {
      useConnectionStore.setState({ viewOnly: false });
      vi.stubGlobal(
        "fetch",
        vi.fn(
          async () =>
            new Response(JSON.stringify({ error: { code: "forbidden", message } }), {
              status: 403,
              headers: { "content-type": "application/json" },
            }),
        ),
      );
      await expect(http.raw(method, path)).rejects.toThrow(message);
      expect(useConnectionStore.getState().viewOnly, `${method} ${path}: ${message}`).toBe(false);
    }
    expect(onAuthLoss).not.toHaveBeenCalled();
  });
});
