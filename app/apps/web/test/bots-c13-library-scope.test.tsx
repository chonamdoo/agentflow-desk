import {
  type BotLibraryEntry,
  type CompiledPageBundle,
  PAGE_COMPILER_VERSION,
} from "@codeden/contracts/bots";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BotRosterItem } from "@/components/bots/bot-workspace";
import { BotsPage } from "@/routes/bots";
import { ClientWrapper, renderWithClient } from "./utils";

const HEX_A = "a".repeat(64);
const HEX_B = "b".repeat(64);

function jsonResponse(payload: unknown, status = 200): Response {
  return new Response(JSON.stringify(payload), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeRosterBot(
  botId: string,
  name: string,
  role: string,
  isPrimary: boolean,
  soulSha256: string,
): BotRosterItem {
  return {
    botId,
    name,
    role,
    isPrimary,
    status: "idle",
    autonomyLevel: 1,
    writeMode: "read_only",
    soulSha256,
    modelLabel: "claude-sonnet-4-6",
    harnessLabel: "claude",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    skills: [],
  };
}

const BOT_A: BotRosterItem = makeRosterBot("bot-a", "Alpha Ops", "Alpha monitoring", true, HEX_A);
const BOT_B: BotRosterItem = makeRosterBot(
  "bot-b",
  "Beta Ledger",
  "Beta ledger checks",
  false,
  HEX_B,
);

const ENTRY_A: BotLibraryEntry = {
  id: "page-a-1",
  botId: "bot-a",
  category: "pages",
  subtype: "bot_page",
  title: "Alpha Only Report",
  integrity: "SEALED",
  expectedSha256: HEX_A,
  observedSha256: HEX_A,
  updatedAt: 2000,
};

const ENTRY_B: BotLibraryEntry = {
  id: "page-b-1",
  botId: "bot-b",
  category: "pages",
  subtype: "bot_page",
  title: "Beta Only Report",
  integrity: "SEALED",
  expectedSha256: HEX_B,
  observedSha256: HEX_B,
  updatedAt: 2001,
};

function makePageBundleResponse(botId: string, pageId: string, title: string): Response {
  const bundle: CompiledPageBundle = {
    pageId,
    botId,
    version: 1,
    compilerVersion: PAGE_COMPILER_VERSION,
    sourceKind: "page_blocks_v1",
    title,
    html: "<!DOCTYPE html><html><body><h1>Bundle</h1></body></html>",
    css: "body{margin:0}",
    cspHeader: "default-src 'none'",
    sandboxAttr: "",
    sourceSha256: HEX_A,
    dataSnapshotSha256: HEX_A,
    compiledSha256: HEX_A,
    assetsSha256: HEX_A,
    styleSha256: "abc",
    inertLinks: [],
    dataSnapshot: { columns: [], rows: [], declaredKpis: [] },
    assets: [],
  };
  const response = jsonResponse({
    page: {
      ...bundle,
      currentVersion: 1,
      ownerId: "local-human",
      approvedVersion: null,
      visibility: "private",
      allowedReaders: [],
      shareApprovalId: null,
      shareApprovalDigest: null,
      bundlePath: `pages/${pageId}`,
      expiresAt: null,
      revokedAt: null,
      createdAt: 1,
      updatedAt: 1,
    },
    bundle,
  });
  response.headers.set("date", new Date(123000).toUTCString());
  return response;
}

describe("C13-DEFECT-2 (#979 / #1333): Bot-scoped libraryEntries ownership and generation guard", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("blocks delayed global loadHydration from overwriting Bot B scoped libraryEntries", async () => {
    const globalLibDeferred = deferred<Response>();

    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const path = new URL(url, "http://localhost").pathname;
      if (path === "/api/bots/status") {
        return Promise.resolve(
          jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true }),
        );
      }
      if (path === "/api/bots") {
        return Promise.resolve(jsonResponse({ bots: [BOT_A, BOT_B] }));
      }
      if (path === "/api/bots/library") {
        return globalLibDeferred.promise;
      }
      if (path === "/api/bots/bot-a/library") {
        return Promise.resolve(jsonResponse({ entries: [ENTRY_A], total: 1 }));
      }
      if (path === "/api/bots/bot-b/library") {
        return Promise.resolve(jsonResponse({ entries: [ENTRY_B], total: 1 }));
      }
      if (path.endsWith("/messages")) {
        return Promise.resolve(jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null }));
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return Promise.resolve(jsonResponse({ runs: [], blocks: [] }));
      }
      return Promise.resolve(jsonResponse({}));
    });

    renderWithClient(<BotsPage initialBots={[BOT_A, BOT_B]} routeBotId="bot-b" />);

    await waitFor(() => {
      expect(screen.getByText("Beta Only Report")).toBeTruthy();
    });
    expect(screen.queryByText("Alpha Only Report")).toBeNull();

    globalLibDeferred.resolve(jsonResponse({ entries: [ENTRY_A, ENTRY_B], total: 2 }));
    await new Promise((resolve) => setTimeout(resolve, 40));

    expect(screen.getByText("Beta Only Report")).toBeTruthy();
    expect(screen.queryByText("Alpha Only Report")).toBeNull();
  });

  it("rejects delayed Bot A scoped response arriving after Bot B scoped response", async () => {
    const botALibDeferred = deferred<Response>();

    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const path = new URL(url, "http://localhost").pathname;
      if (path === "/api/bots/status") {
        return Promise.resolve(
          jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true }),
        );
      }
      if (path === "/api/bots") {
        return Promise.resolve(jsonResponse({ bots: [BOT_A, BOT_B] }));
      }
      if (path === "/api/bots/library") {
        return Promise.resolve(jsonResponse({ entries: [ENTRY_A, ENTRY_B], total: 2 }));
      }
      if (path === "/api/bots/bot-a/library") {
        return botALibDeferred.promise;
      }
      if (path === "/api/bots/bot-b/library") {
        return Promise.resolve(jsonResponse({ entries: [ENTRY_B], total: 1 }));
      }
      if (path.endsWith("/messages")) {
        return Promise.resolve(jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null }));
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return Promise.resolve(jsonResponse({ runs: [], blocks: [] }));
      }
      return Promise.resolve(jsonResponse({}));
    });

    const { rerender } = renderWithClient(
      <BotsPage initialBots={[BOT_A, BOT_B]} routeBotId="bot-a" />,
    );

    await new Promise((resolve) => setTimeout(resolve, 20));

    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} routeBotId="bot-b" />
      </ClientWrapper>,
    );

    await waitFor(() => {
      expect(screen.getByText("Beta Only Report")).toBeTruthy();
    });

    botALibDeferred.resolve(jsonResponse({ entries: [ENTRY_A], total: 1 }));
    await new Promise((resolve) => setTimeout(resolve, 40));

    expect(screen.getByText("Beta Only Report")).toBeTruthy();
    expect(screen.queryByText("Alpha Only Report")).toBeNull();
  });

  it("clears Bot A entries immediately on switch to empty/failing Bot B even with non-empty initialLibrary and makes 0 cross-bot /bundle calls", async () => {
    const botBLibDeferred = deferred<Response>();
    const bundleCalls: string[] = [];
    let botBMode: "delayed" | "error" | "empty" = "delayed";

    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const path = new URL(url, "http://localhost").pathname;
      if (path.includes("/bundle")) {
        bundleCalls.push(path);
        if (path === "/api/bots/bot-a/pages/page-a-1/bundle") {
          return Promise.resolve(makePageBundleResponse("bot-a", "page-a-1", "Alpha Only Report"));
        }
        return Promise.resolve(jsonResponse({ error: "cross_bot_bundle_forbidden" }, 404));
      }
      if (path === "/api/bots/status") {
        return Promise.resolve(
          jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true }),
        );
      }
      if (path === "/api/bots") {
        return Promise.resolve(jsonResponse({ bots: [BOT_A, BOT_B] }));
      }
      if (path === "/api/bots/library") {
        return Promise.resolve(jsonResponse({ entries: [ENTRY_A], total: 1 }));
      }
      if (path === "/api/bots/bot-a/library") {
        return Promise.resolve(jsonResponse({ entries: [ENTRY_A], total: 1 }));
      }
      if (path === "/api/bots/bot-b/library") {
        if (botBMode === "delayed") return botBLibDeferred.promise;
        if (botBMode === "error") return Promise.resolve(jsonResponse({ error: "boom" }, 500));
        return Promise.resolve(jsonResponse({ entries: [], total: 0 }));
      }
      if (path.endsWith("/messages")) {
        return Promise.resolve(jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null }));
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return Promise.resolve(jsonResponse({ runs: [], blocks: [] }));
      }
      return Promise.resolve(jsonResponse({}));
    });

    const { rerender } = renderWithClient(
      <BotsPage initialBots={[BOT_A, BOT_B]} initialLibrary={[ENTRY_A]} routeBotId="bot-a" />,
    );

    await waitFor(() => {
      expect(screen.getByText("Alpha Only Report")).toBeTruthy();
    });

    fireEvent.click(screen.getByText("Alpha Only Report"));
    await waitFor(() => {
      expect(bundleCalls).toEqual(["/api/bots/bot-a/pages/page-a-1/bundle"]);
    });

    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} initialLibrary={[ENTRY_A]} routeBotId="bot-b" />
      </ClientWrapper>,
    );

    expect(screen.queryByText("Alpha Only Report")).toBeNull();
    expect(screen.queryByTestId("bot-pages-viewer")).toBeNull();

    botBLibDeferred.resolve(jsonResponse({ error: "upstream_fail" }, 500));
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(screen.queryByText("Alpha Only Report")).toBeNull();

    botBMode = "empty";
    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} initialLibrary={[ENTRY_A]} routeBotId="bot-a" />
      </ClientWrapper>,
    );
    await waitFor(() => {
      expect(screen.getByText("Alpha Only Report")).toBeTruthy();
    });

    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} initialLibrary={[ENTRY_A]} routeBotId="bot-b" />
      </ClientWrapper>,
    );
    expect(screen.queryByText("Alpha Only Report")).toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(screen.queryByText("Alpha Only Report")).toBeNull();

    expect(bundleCalls.filter((p) => p.includes("/api/bots/bot-b/"))).toEqual([]);
    expect(bundleCalls).toEqual(["/api/bots/bot-a/pages/page-a-1/bundle"]);
  });

  it("asks for the latest conversation on A->B->A switch and replaces cached rows when conversationId changes", async () => {
    const botAReturnDeferred = deferred<Response>();
    const botAMessageUrls: string[] = [];
    let botAMessageCalls = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const parsed = new URL(
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url,
        "http://localhost",
      );
      const path = parsed.pathname;
      if (path === "/api/bots/status") {
        return Promise.resolve(
          jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true }),
        );
      }
      if (path === "/api/bots") {
        return Promise.resolve(jsonResponse({ bots: [BOT_A, BOT_B] }));
      }
      if (path === "/api/bots/bot-a/messages") {
        botAMessageCalls += 1;
        botAMessageUrls.push(`${parsed.pathname}${parsed.search}`);
        if (botAMessageCalls === 1) {
          return Promise.resolve(
            jsonResponse({
              ok: true,
              botId: "bot-a",
              conversationId: "conv-a-1",
              hasMore: false,
              nextBeforeSeq: null,
              messages: [
                {
                  messageId: "m-a-1",
                  conversationId: "conv-a-1",
                  botId: "bot-a",
                  seq: 1,
                  pageSeq: "10",
                  role: "assistant",
                  content: "첫 대화 메시지",
                  phase: "done",
                  isFinal: true,
                  createdAt: 1000,
                },
              ],
            }),
          );
        }
        return botAReturnDeferred.promise;
      }
      if (path === "/api/bots/bot-b/messages") {
        return Promise.resolve(
          jsonResponse({
            ok: true,
            botId: "bot-b",
            conversationId: "conv-b-1",
            hasMore: false,
            nextBeforeSeq: null,
            messages: [
              {
                messageId: "m-b-1",
                conversationId: "conv-b-1",
                botId: "bot-b",
                seq: 1,
                pageSeq: "11",
                role: "assistant",
                content: "베타 대화 메시지",
                phase: "done",
                isFinal: true,
                createdAt: 1001,
              },
            ],
          }),
        );
      }
      if (path.endsWith("/library")) {
        return Promise.resolve(jsonResponse({ entries: [], total: 0 }));
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return Promise.resolve(jsonResponse({ runs: [], blocks: [] }));
      }
      return Promise.resolve(jsonResponse({}));
    });

    const { rerender } = render(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} routeBotId="bot-a" />
      </ClientWrapper>,
    );
    await waitFor(() => expect(screen.getByText("첫 대화 메시지")).toBeTruthy());

    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} routeBotId="bot-b" />
      </ClientWrapper>,
    );
    await waitFor(() => expect(screen.getByText("베타 대화 메시지")).toBeTruthy());

    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[BOT_A, BOT_B]} routeBotId="bot-a" />
      </ClientWrapper>,
    );
    await waitFor(() => expect(botAMessageCalls).toBe(2));
    expect(screen.getByText("첫 대화 메시지")).toBeTruthy();
    for (const rawUrl of botAMessageUrls) {
      expect(new URL(rawUrl, "http://localhost").searchParams.get("conversationId")).toBeNull();
    }

    botAReturnDeferred.resolve(
      jsonResponse({
        ok: true,
        botId: "bot-a",
        conversationId: "conv-a-2",
        hasMore: false,
        nextBeforeSeq: null,
        messages: [
          {
            messageId: "m-a-2",
            conversationId: "conv-a-2",
            botId: "bot-a",
            seq: 1,
            pageSeq: "20",
            role: "assistant",
            content: "새 대화 메시지",
            phase: "done",
            isFinal: true,
            createdAt: 2000,
          },
        ],
      }),
    );

    await waitFor(() => expect(screen.getByText("새 대화 메시지")).toBeTruthy());
    expect(screen.queryByText("첫 대화 메시지")).toBeNull();
    expect(botAMessageCalls).toBe(2);
  });

  it("hides Bot A errors and live computer panel after switching to Bot B, including late Bot A failures", async () => {
    const botALateFailure = deferred<Response>();
    let botAPatches = 0;
    const botALive: BotRosterItem = { ...BOT_A, status: "paused", computerState: "bot_control" };
    const botBLive: BotRosterItem = { ...BOT_B, computerState: "bot_control" };

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const path = new URL(url, "http://localhost").pathname;
      const method = (init?.method ?? "GET").toUpperCase();
      if (path === "/api/bots/status") {
        return Promise.resolve(
          jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true }),
        );
      }
      if (path === "/api/bots") {
        return Promise.resolve(
          jsonResponse({
            bots: [
              { ...botALive, displayName: botALive.name, state: "paused" },
              { ...botBLive, displayName: botBLive.name, state: "active" },
            ],
          }),
        );
      }
      if (path === "/api/bots/bot-a" && method === "PATCH") {
        botAPatches += 1;
        if (botAPatches === 1) {
          return Promise.resolve(jsonResponse({ error: "Alpha first error" }, 500));
        }
        return botALateFailure.promise;
      }
      if (path.endsWith("/messages")) {
        return Promise.resolve(jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null }));
      }
      if (path.endsWith("/library")) {
        return Promise.resolve(jsonResponse({ entries: [], total: 0 }));
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return Promise.resolve(jsonResponse({ runs: [], blocks: [] }));
      }
      return Promise.resolve(jsonResponse({}));
    });

    const { rerender } = renderWithClient(
      <BotsPage initialBots={[botALive, botBLive]} routeBotId="bot-a" />,
    );

    fireEvent.click(await screen.findByTestId("live-computer-toggle-btn"));
    expect(screen.getByTestId("live-computer-panel")).toBeTruthy();

    expect(screen.queryByTestId("bot-guidance-toggle-state-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("bot-guidance-settings-btn"));
    expect(screen.getByTestId("bot-inspector")).toBeTruthy();

    fireEvent.click(screen.getByTestId("inspector-toggle-bot-state"));
    await waitFor(() =>
      expect(screen.getByTestId("bots-dispatch-error").textContent).toContain("Alpha first error"),
    );

    fireEvent.click(screen.getByTestId("inspector-toggle-bot-state"));
    await waitFor(() => expect(botAPatches).toBe(2));

    rerender(
      <ClientWrapper>
        <BotsPage initialBots={[botALive, botBLive]} routeBotId="bot-b" />
      </ClientWrapper>,
    );

    await waitFor(() => expect(screen.queryByTestId("bots-dispatch-error")).toBeNull());
    expect(screen.queryByTestId("live-computer-panel")).toBeNull();

    botALateFailure.resolve(jsonResponse({ error: "Alpha late error" }, 500));
    await new Promise((resolve) => setTimeout(resolve, 40));

    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
  });
});
