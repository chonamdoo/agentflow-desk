import type { BotRealtimeEvent, UiServerMessage } from "@codeden/contracts";
import {
  type BotLibraryEntry,
  type CompiledPageBundle,
  PAGE_COMPILER_VERSION,
  type ScenarioPackV1,
} from "@codeden/contracts/bots";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BotCardItem } from "@/components/bots/bot-cards";
import { MobileNavDrawer } from "@/components/shell/mobile-nav";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { SidebarRail } from "@/components/shell/sidebar/sidebar-rail";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";
import { ClientWrapper, renderWithClient } from "./utils";

const HEX_A = "a".repeat(64);
const HEX_B = "b".repeat(64);
const HEX_C = "c".repeat(64);

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  readonly url: string;
  readonly withCredentials: boolean;
  closed = false;
  private readonly listeners = new Map<string, Set<EventListener>>();

  constructor(url: string, init?: EventSourceInit) {
    this.url = url;
    this.withCredentials = Boolean(init?.withCredentials);
    FakeEventSource.instances.push(this);
  }

  addEventListener(type: string, listener: EventListener): void {
    const set = this.listeners.get(type) ?? new Set<EventListener>();
    set.add(listener);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, listener: EventListener): void {
    this.listeners.get(type)?.delete(listener);
  }

  emit(type: string, data?: unknown): void {
    const set = this.listeners.get(type);
    if (!set) return;
    const evt =
      data === undefined
        ? new Event(type)
        : new MessageEvent(type, { data: typeof data === "string" ? data : JSON.stringify(data) });
    for (const listener of set) {
      listener(evt);
    }
  }

  close(): void {
    this.closed = true;
  }
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeSamplePack(): ScenarioPackV1 {
  return {
    schema: "afdesk.scenario-pack",
    version: 1,
    packId: "research_watch",
    packVersion: 1,
    title: "Research & Watch Bot",
    summary: "Monitors allowlisted feeds with zero-LLM quiet ticks.",
    category: "research_watch",
    domain: "research",
    executionProfile: "standard",
    instructionsMd: "Monitor configured feeds and seal grounded reports.",
    setupNoteMd: "Connect public HTTPS sources.",
    sampleOutputMd: "# Daily Brief",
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
    connectorSlots: [
      {
        slot: "web_feeds",
        connectorKind: "http.feed",
        access: "read",
        required: true,
      },
    ],
    requestedCapabilities: ["net.fetch.public_https"],
    deliverables: [
      {
        deliverableId: "research_brief",
        type: "research_report",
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

function makeSampleBundle(): CompiledPageBundle {
  return {
    pageId: "page-daily-1",
    botId: "bot-chief",
    version: 1,
    compilerVersion: PAGE_COMPILER_VERSION,
    sourceKind: "page_blocks_v1",
    title: "Daily Ops Report",
    html: "<!DOCTYPE html><html><body><h1>Ops Report</h1></body></html>",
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
}

function pageResponse(bundle: CompiledPageBundle, expiresAt: number | null = null) {
  const response = jsonResponse({
    page: {
      ...bundle,
      currentVersion: bundle.version,
      ownerId: "local-human",
      approvedVersion: null,
      visibility: "private",
      allowedReaders: [],
      shareApprovalId: null,
      shareApprovalDigest: null,
      bundlePath: `pages/${bundle.pageId}`,
      expiresAt,
      revokedAt: null,
      createdAt: 1,
      updatedAt: 1,
    },
    bundle,
  });
  response.headers.set("date", new Date(123000).toUTCString());
  return response;
}

function makeSampleCards(): BotCardItem[] {
  return [
    {
      cardId: "card-appr-1",
      approvalId: "appr-1",
      kind: "approval",
      botId: "bot-chief",
      botName: "Chief of Staff",
      runId: "run-1",
      descriptor: { tool: "send:email", actionClass: "send", target: "ops@example.com" },
      botExplanation: "Send daily ops digest",
      payloadSha256: HEX_A,
      policyEpoch: 3,
      expiresAt: "2026-11-26T00:00:00Z",
      actions: [
        { id: "a1", action: "approve", label: "승인", variant: "primary" },
        { id: "a2", action: "deny", label: "거절", variant: "danger" },
        { id: "a3", action: "skip", label: "건너뛰기" },
      ],
      source: "bot_approval",
    },
    {
      cardId: "card-signoff-1",
      approvalId: "appr-signoff",
      kind: "signoff",
      botId: "bot-chief",
      botName: "Chief of Staff",
      runId: "run-1",
      descriptor: {
        tool: "deliverable:signoff",
        actionClass: "signoff",
        target: "report.pdf",
        artifactFilename: "report.pdf",
      },
      payloadSha256: HEX_B,
      policyEpoch: 3,
      expiresAt: "2026-11-26T00:00:00Z",
      actions: [{ id: "s1", action: "signoff", label: "검수 완료", variant: "primary" }],
      source: "signoff_deliverable",
    },
    {
      cardId: "card-gov-1",
      approvalId: "appr-gov",
      kind: "governance",
      botId: "bot-chief",
      botName: "Chief of Staff",
      runId: "run-1",
      descriptor: { tool: "governance:churn", actionClass: "governance", target: "morning-brief" },
      payloadSha256: HEX_C,
      policyEpoch: 3,
      expiresAt: "2026-11-26T00:00:00Z",
      actions: [
        { id: "g1", action: "pause_routine", label: "루틴 중지" },
        { id: "g2", action: "run_less_often", label: "주기 완화" },
      ],
      source: "needs_you_run",
    },
    {
      cardId: "card-q-1",
      approvalId: "appr-q",
      kind: "question",
      botId: "bot-chief",
      botName: "Chief of Staff",
      runId: "run-q-1",
      descriptor: { tool: "ask:owner", actionClass: "read", target: "Schedule window" },
      payloadSha256: HEX_A,
      policyEpoch: 3,
      expiresAt: "2026-11-26T00:00:00Z",
      actions: [{ id: "q1", action: "answer", label: "응답 제출", variant: "primary" }],
      source: "needs_you_run",
      questionOptions: ["09:00", "14:00"],
    },
  ];
}

afterEach(() => {
  cleanup();
  window.sessionStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  FakeEventSource.instances = [];
  useUiStore.setState({ navOpen: false });
});

describe("work board search on /bots", () => {
  it("sends the waiting search while the page is open and drops it once the page closes", async () => {
    const searches: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const search = url.searchParams.get("search");
      if (url.pathname === "/api/bots/board" && search) searches.push(search);
      return jsonResponse({});
    });
    const typeSearch = async (text: string) => {
      const view = renderWithClient(<BotsPage />);
      fireEvent.click(await screen.findByTestId("work-board-toggle"));
      const box = screen.getByLabelText("Search work");
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
      fireEvent.change(box, { target: { value: text } });
      return view;
    };
    try {
      const open = await typeSearch("stays");
      await act(async () => {
        vi.advanceTimersByTime(300);
      });
      expect(searches).toEqual(["stays"]);
      open.unmount();
      window.sessionStorage.clear();
      vi.useRealTimers();

      const closed = await typeSearch("leaves");
      closed.unmount();
      vi.advanceTimersByTime(1_000);
      expect(searches).toEqual(["stays"]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("Track 2A Shell Navigation for /bots", () => {
  it("renders /bots navigation links in Sidebar, SidebarRail, and MobileNavDrawer", async () => {
    const sidebar = renderWithClient(<Sidebar width={260} />, undefined, { withRouter: true });
    fireEvent.click(await screen.findByTestId("sidebar-tools-btn"));
    const sidebarLink = await screen.findByRole("link", { name: "My bots and groups" });
    expect(sidebarLink.getAttribute("href")).toBe("/bots");
    await sidebar.queryClient.cancelQueries();
    sidebar.queryClient.clear();
    cleanup();

    const rail = renderWithClient(<SidebarRail />, undefined, { withRouter: true });
    const railLink = await screen.findByRole("link", { name: "Bots" });
    expect(railLink.getAttribute("href")).toBe("/bots");
    await rail.queryClient.cancelQueries();
    rail.queryClient.clear();
    cleanup();

    const mobile = renderWithClient(<MobileNavDrawer />, undefined, { withRouter: true });
    await waitFor(() => {
      expect(useUiStore.getState().navOpen).toBe(false);
    });
    act(() => {
      useUiStore.getState().setNavOpen(true);
    });
    const drawer = await screen.findByTestId("mobile-nav");
    fireEvent.click(within(drawer).getByTestId("sidebar-tools-btn"));
    const mobileBotsLink = await screen.findByRole("link", { name: "My bots and groups" });
    expect(mobileBotsLink.getAttribute("href")).toBe("/bots");
    await mobile.queryClient.cancelQueries();
    mobile.queryClient.clear();
  });
});

describe("Track 2A BotsPage Live Hydration, Tickets, Callbacks, E-Stop, Packs & P4.5 Panels", () => {
  it("hydrates live data, dispatches signed ActionTickets and answers, wires inspector callbacks and SSE stream, toggles E-Stop, creates bots, installs packs, and opens P4.5 pages", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    const createdObjectUrls: string[] = [];
    const revokedObjectUrls: string[] = [];
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => {
      const next = `blob:live/${createdObjectUrls.length + 1}`;
      createdObjectUrls.push(next);
      return next;
    });
    vi.spyOn(URL, "revokeObjectURL").mockImplementation((u) => {
      revokedObjectUrls.push(u);
    });

    let estopState = false;
    const sampleCards = makeSampleCards();
    const samplePack = makeSamplePack();
    const sampleBundle = makeSampleBundle();
    const libraryEntries: BotLibraryEntry[] = [
      {
        id: "page-daily-1",
        botId: "bot-chief",
        category: "pages",
        subtype: "bot_page",
        title: "Daily Ops Report",
        integrity: "SEALED",
        expectedSha256: HEX_A,
        observedSha256: HEX_A,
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
          estopEpoch: 2,
          runDriverRunning: true,
          classBEnabled: true,
          arbiterOwner: "bot",
          takeoverState: "AUTONOMOUS",
        });
      }
      if (method === "GET" && path === "/api/bots") {
        const created = calls.find((c) => c.method === "POST" && c.path === "/api/bots")?.body as
          | { displayName: string; slug: string; role: string }
          | undefined;
        const hasCommittedPack = calls.some(
          (c) => c.method === "POST" && c.path === "/api/bots/packs/commit",
        );
        return jsonResponse({
          bots: [
            {
              botId: "bot-chief",
              slug: "chief-of-staff",
              displayName: "Chief of Staff",
              kind: "primary",
              role: "Operations Coordinator",
              soulSha256: HEX_A,
              autonomyLevel: 2,
              execTier: 1,
              policyEpoch: 3,
              state: "active",
            },
            ...(hasCommittedPack
              ? [
                  {
                    botId: "bot-rw-1",
                    slug: "research-watch",
                    displayName: "Research & Watch Bot",
                    kind: "specialist",
                    role: "Monitors allowlisted feeds",
                    soulSha256: HEX_B,
                    autonomyLevel: 0,
                    execTier: 1,
                    policyEpoch: 3,
                    state: "active",
                  },
                ]
              : []),
            ...(created
              ? [
                  {
                    botId: "bot-new-1",
                    slug: created.slug,
                    displayName: created.displayName,
                    kind: "specialist",
                    role: created.role,
                    soulSha256: HEX_B,
                    autonomyLevel: 0,
                    execTier: 1,
                    policyEpoch: 1,
                    state: "active",
                  },
                ]
              : []),
          ],
        });
      }
      if (method === "POST" && path === "/api/bots") {
        const body = parsedBody as { displayName: string; slug: string; role: string };
        return jsonResponse(
          {
            bot: {
              botId: "bot-new-1",
              slug: body.slug,
              displayName: body.displayName,
              kind: "specialist",
              role: body.role,
              soulSha256: HEX_B,
              autonomyLevel: 0,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
            warnings: [],
          },
          201,
        );
      }
      if (method === "GET" && path === "/api/bots/bot-chief") {
        return jsonResponse({
          bot: {
            botId: "bot-chief",
            slug: "chief-of-staff",
            displayName: "Chief of Staff",
            kind: "primary",
            role: "Operations Coordinator",
            soulSha256: HEX_A,
            autonomyLevel: 2,
            execTier: 1,
            policyEpoch: 3,
            state: "active",
          },
          providerBinding: { harness: "claude-code", model: "claude-opus-4-7" },
          currentRunId: "run-1",
          computerState: "bot_control",
          ephemeralSessions: [{ botId: "eph-1", displayName: "Temp Audit" }],
          memoryNotes: [
            {
              noteId: "note-1",
              title: "Always double-check totals",
              provenance: "owner",
              status: "active",
            },
          ],
          guards: [{ guard: "financial", mode: "ask_every_time" }],
          capabilities: [{ capability: "email.send" }],
          routines: [
            {
              routineId: "rt-morning",
              triggerKind: "cron",
              state: "ok",
            },
          ],
          deliverables: [
            {
              deliverableId: "del-1",
              type: "pdf",
              receiptState: "sealed",
            },
          ],
          vaultCredentialRefs: [{ refId: "vault:crm", connectorId: "crm" }],
          usageSummary: { tokens24h: 4200, costUsd24h: 0.25 },
        });
      }
      if (method === "PATCH" && path === "/api/bots/bot-chief") {
        return jsonResponse({
          bot: {
            botId: "bot-chief",
            slug: "chief-of-staff",
            displayName: "Chief of Staff",
            kind: "primary",
            role: "Operations Coordinator",
            soulSha256: HEX_A,
            autonomyLevel: (parsedBody as { autonomyLevel?: number }).autonomyLevel ?? 2,
            execTier: 1,
            policyEpoch: 4,
            state: (parsedBody as { state?: string }).state ?? "active",
          },
        });
      }
      if (method === "DELETE" && path === "/api/bots/bot-chief") {
        return jsonResponse({ archived: true });
      }
      if (method === "GET" && path === "/api/bots/approvals") {
        return jsonResponse({ estop: estopState, approvals: [], cards: sampleCards });
      }
      if (method === "GET" && path === "/api/bots/packs") {
        return jsonResponse({ packs: [samplePack] });
      }
      if (method === "GET" && path === "/api/bots/rooms") {
        return jsonResponse({
          rooms: [
            {
              roomId: "room-launch",
              name: "#launch-content",
              memberCount: 3,
              activeChainStatus: "idle",
            },
          ],
        });
      }
      if (method === "GET" && path === "/api/studios") {
        return jsonResponse({
          studios: [{ id: "st-shorts", name: "Shorts Studio", category: "shorts", updatedAt: "" }],
        });
      }
      if (method === "GET" && path === "/api/af/state") {
        return jsonResponse({
          projects: [{ id: "proj-core", name: "agentflow-core", path: "/repos/core" }],
        });
      }
      if (
        method === "GET" &&
        (path === "/api/bots/library" || path === "/api/bots/bot-chief/library")
      ) {
        return jsonResponse({ entries: libraryEntries, total: libraryEntries.length });
      }
      if (method === "GET" && path === "/api/bots/bot-chief/worktrees") {
        return jsonResponse({ worktrees: [] });
      }
      if (method === "GET" && path === "/api/bots/bot-chief/pages/page-daily-1/bundle") {
        return pageResponse(sampleBundle, 183000);
      }
      if (method === "POST" && path === "/api/bots/tickets/issue") {
        const body = parsedBody as {
          approvalId: string;
          cardId: string;
          action: string;
          payloadSha256: string;
          policyEpoch: number;
        };
        return jsonResponse(
          {
            ticket: {
              ticketId: `tkt_${body.action}_1234`,
              cardId: body.cardId,
              approvalId: body.approvalId,
              action: body.action,
              payloadSha256: body.payloadSha256,
              botId: "bot-chief",
              policyEpoch: body.policyEpoch,
              channel: "desktop",
              deviceBinding: "local-human",
              exp: Math.floor(Date.now() / 1000) + 600,
              nonce: "0123456789abcdef0123456789abcdef",
              mac: HEX_A,
            },
          },
          201,
        );
      }
      if (method === "POST" && path === "/api/bots/tickets/dispatch") {
        return jsonResponse({ dispatched: true });
      }
      if (method === "POST" && path === "/api/bots/estop") {
        const body = parsedBody as { active: boolean };
        estopState = body.active;
        return jsonResponse({ estop: estopState, estopEpoch: 3 });
      }
      if (method === "POST" && path === "/api/bots/packs/preview") {
        return jsonResponse({
          intentId: "intent-rw-1",
          ownerId: "local-human",
          format: "native_recipe_v2",
          importerVersion: 1,
          bundleSha256: HEX_A,
          previewSha256: HEX_B,
          packSha256: HEX_C,
          pack: samplePack,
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
      if (method === "POST" && path === "/api/bots/packs/install-approvals") {
        return jsonResponse({ approval: { approvalId: "inst-appr-1" } }, 201);
      }
      if (method === "POST" && path === "/api/bots/packs/install-approvals/inst-appr-1/approve") {
        return jsonResponse({ approved: true, approvalId: "inst-appr-1" });
      }
      if (method === "POST" && path === "/api/bots/packs/commit") {
        return jsonResponse({ status: "created", intentId: "intent-rw-1", botId: "bot-rw-1" });
      }
      return jsonResponse({});
    });

    const onTicketDispatched = vi.fn();
    const { rerender, queryClient: outerQueryClient } = renderWithClient(
      <BotsPage routeBotId="bot-chief" onTicketDispatched={onTicketDispatched} />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("bot-inline-approvals")).toBeTruthy();
      expect(screen.getByTestId("bots-status-bar").textContent).toContain("정상 동작 중");
    });

    expect(screen.getByTestId("desk-action-summary-card-appr-1").textContent).toContain(
      "Nara 검증 요약",
    );
    expect(screen.getByTestId("desk-action-summary-card-appr-1").textContent).not.toContain("Desk");

    const approvalCard = screen.getByTestId("bot-card-card-appr-1");
    fireEvent.click(within(approvalCard).getByRole("button", { name: "승인" }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots/tickets/issue" &&
            (c.body as { action?: string })?.action === "approve",
        ),
      ).toBe(true);
      expect(
        calls.some(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots/tickets/dispatch" &&
            (c.body as { kind?: string; ticket?: { action?: string } })?.kind === "ticket" &&
            (c.body as { ticket?: { action?: string } })?.ticket?.action === "approve",
        ),
      ).toBe(true);
    });

    fireEvent.click(within(approvalCard).getByRole("button", { name: "거절" }));
    fireEvent.click(within(approvalCard).getByRole("button", { name: "건너뛰기" }));

    const signoffCard = screen.getByTestId("bot-card-card-signoff-1");
    fireEvent.click(within(signoffCard).getByRole("checkbox"));
    fireEvent.click(within(signoffCard).getByRole("button", { name: "검수 완료" }));

    const govCard = screen.getByTestId("bot-card-card-gov-1");
    fireEvent.click(within(govCard).getByRole("button", { name: "루틴 중지" }));
    fireEvent.click(within(govCard).getByRole("button", { name: "주기 완화" }));

    const questionCard = screen.getByTestId("bot-card-card-q-1");
    fireEvent.click(within(questionCard).getByRole("radio", { name: "14:00" }));
    fireEvent.click(within(questionCard).getByRole("button", { name: "응답 제출" }));

    await waitFor(() => {
      const issuedActions = calls
        .filter((c) => c.method === "POST" && c.path === "/api/bots/tickets/issue")
        .map((c) => (c.body as { action: string }).action);
      expect(issuedActions).toEqual(
        expect.arrayContaining([
          "approve",
          "deny",
          "skip",
          "signoff",
          "pause_routine",
          "run_less_often",
        ]),
      );
      const answerCall = calls.find(
        (c) =>
          c.method === "POST" &&
          c.path === "/api/bots/tickets/dispatch" &&
          (c.body as { kind?: string })?.kind === "answer",
      );
      expect(answerCall?.body).toMatchObject({
        kind: "answer",
        cardId: "card-q-1",
        botId: "bot-chief",
        runId: "run-q-1",
        selectedOption: "14:00",
      });
    });

    fireEvent.click(screen.getByTestId("live-computer-toggle-btn"));
    await waitFor(() => {
      expect(FakeEventSource.instances).toHaveLength(1);
    });
    const stream = FakeEventSource.instances[0] as FakeEventSource;
    expect(stream.url).toContain("/api/bots/bot-chief/computer/stream");
    stream.emit("open");
    stream.emit("frame", {
      type: "frame",
      botId: "bot-chief",
      seq: 1,
      capturedAt: 1000,
      mimeType: "image/png",
      dataBase64: "iVBORw0KGgo=",
      width: 640,
      height: 480,
      url: "https://example.com",
      redacted: false,
      computerState: "bot_control",
    });
    await waitFor(() => {
      expect(screen.getByTestId("live-computer-frame-panel")).toBeTruthy();
    });
    expect(
      within(screen.getByTestId("live-computer-frame-panel")).getByRole("img", {
        name: /Live computer frame for/,
      }),
    ).toBeTruthy();
    stream.emit("status", {
      type: "status",
      botId: "bot-chief",
      computerState: "user_takeover",
      takeoverState: "user_takeover",
      arbiterOwner: "user",
      estop: false,
    });
    await waitFor(() => {
      const framePanel = screen.getByTestId("live-computer-frame-panel");
      expect(within(framePanel).queryByRole("img")).toBeNull();
      expect(framePanel.textContent).toContain("차단됨");
      expect(framePanel.textContent).toContain("직접 제어 중 · 화면 관측이 가려졌습니다");
    });

    const livePanel = screen.getByTestId("live-computer-panel");
    fireEvent.click(within(livePanel).getByRole("button", { name: "직접 제어" }));
    fireEvent.click(within(livePanel).getByRole("button", { name: "봇에게 돌려주기" }));
    await waitFor(() => {
      const controlActions = calls
        .filter(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots/tickets/dispatch" &&
            (c.body as { kind?: string })?.kind === "control",
        )
        .map((c) => (c.body as { action: string }).action);
      expect(controlActions).toEqual(expect.arrayContaining(["take_control", "hand_back"]));
    });

    fireEvent.click(screen.getByTestId("live-computer-toggle-btn"));
    expect(stream.closed).toBe(true);

    expect(screen.queryByTestId("bot-inspector")).toBeNull();
    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    const inspector = screen.getByTestId("bot-inspector");
    fireEvent.click(within(inspector).getByRole("tab", { name: "확인 기준" }));
    fireEvent.click(within(inspector).getByTestId("autonomy-mode-btn-1"));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "PATCH" &&
            c.path === "/api/bots/bot-chief" &&
            (c.body as { autonomyLevel?: number })?.autonomyLevel === 1,
        ),
      ).toBe(true);
    });

    fireEvent.click(screen.getByTestId("bot-back-to-list-btn"));
    fireEvent.click(screen.getByTestId("install-pack-btn-research_watch"));
    await waitFor(() => {
      expect(screen.getByTestId("bot-pack-installer-modal")).toBeTruthy();
    });
    const modal = screen.getByTestId("bot-pack-installer-modal");
    fireEvent.click(within(modal).getByRole("checkbox"));
    fireEvent.click(within(modal).getByRole("button", { name: "안전 모드로 추가" }));
    await waitFor(() => {
      expect(
        calls.some((c) => c.method === "POST" && c.path === "/api/bots/packs/install-approvals"),
      ).toBe(true);
      expect(
        calls.some(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots/packs/install-approvals/inst-appr-1/approve",
        ),
      ).toBe(true);
      expect(calls.some((c) => c.method === "POST" && c.path === "/api/bots/packs/commit")).toBe(
        true,
      );
      expect(screen.getByTestId("bot-back-to-list-btn")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("bot-back-to-list-btn"));
    fireEvent.click(screen.getByTestId("open-create-bot-btn"));
    const createDialog = screen.getByTestId("bot-create-modal");
    fireEvent.change(within(createDialog).getByLabelText("Bot display name"), {
      target: { value: "Finance Ops" },
    });
    fireEvent.change(within(createDialog).getByLabelText("Bot role"), {
      target: { value: "Daily ledger checks" },
    });
    fireEvent.click(within(createDialog).getByRole("button", { name: "Create Bot" }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots" &&
            (c.body as { slug?: string })?.slug === "finance-ops",
        ),
      ).toBe(true);
    });

    await waitFor(() => expect(screen.queryByText("Daily Ops Report")).toBeNull());
    await outerQueryClient.cancelQueries();
    await waitFor(() => expect(outerQueryClient.isFetching()).toBe(0));
    outerQueryClient.clear();
    rerender(
      <ClientWrapper>
        <BotsPage
          key="reopen-bot-chief"
          routeBotId="bot-chief"
          onTicketDispatched={onTicketDispatched}
        />
      </ClientWrapper>,
    );
    await waitFor(() => {
      expect(screen.getByText("Daily Ops Report")).toBeTruthy();
    });

    expect(screen.queryByTestId("walkthrough-svg")).toBeNull();
    expect(calls.some((c) => c.path.endsWith("/walkthrough"))).toBe(false);
    vi.useFakeTimers({ toFake: ["Date", "performance", "setTimeout", "clearTimeout"] });
    try {
      const bundleFetches = () =>
        calls.filter((c) => c.path === "/api/bots/bot-chief/pages/page-daily-1/bundle").length;
      await act(async () => {
        fireEvent.click(screen.getByText("Daily Ops Report"));
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(screen.getByTestId("bot-pages-viewer")).toBeTruthy();
      expect(screen.getByTestId("sandboxed-page-iframe").getAttribute("sandbox")).toBe("");
      const fetchesAfterOpen = bundleFetches();
      const beforeSleepMono = performance.now();
      await act(async () => {
        vi.setSystemTime(Date.now() + 120000);
        await vi.advanceTimersByTimeAsync(15000);
      });
      expect(performance.now() - beforeSleepMono).toBe(15000);
      expect(screen.queryByTestId("bot-pages-viewer")).toBeNull();
      expect(bundleFetches()).toBe(fetchesAfterOpen);

      await act(async () => {
        fireEvent.click(screen.getByText("Daily Ops Report"));
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(screen.getByTestId("bot-pages-viewer")).toBeTruthy();
      const fetchesAfterReopen = bundleFetches();
      Object.defineProperty(document, "visibilityState", {
        configurable: true,
        get: () => "hidden",
      });
      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(vi.getTimerCount()).toBe(0);
      await act(async () => {
        vi.setSystemTime(Date.now() + 120000);
        Object.defineProperty(document, "visibilityState", {
          configurable: true,
          get: () => "visible",
        });
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(screen.queryByTestId("bot-pages-viewer")).toBeNull();
      expect(bundleFetches()).toBe(fetchesAfterReopen);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      Object.defineProperty(document, "visibilityState", {
        configurable: true,
        get: () => "visible",
      });
      vi.useRealTimers();
    }

    fireEvent.click(within(screen.getByTestId("bots-status-bar")).getByLabelText("운영 상태 더보기"));
    fireEvent.click(await screen.findByTestId("estop-toggle-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("bots-status-bar").textContent).toContain("전체 봇 멈춤 활성");
    });
    fireEvent.click(screen.getByTestId("estop-toggle-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("bots-status-bar").textContent).toContain("정상 동작 중");
    });

    expect(onTicketDispatched).toHaveBeenCalled();
  });

  it("reports Nara server unreachable copy without Desk branding when dispatch fails offline", async () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("offline"));

    renderWithClient(
      <BotsPage
        routeBotId="bot-1"
        initialNeedsYouCards={[
          {
            cardId: "card-offline",
            approvalId: "appr-offline",
            kind: "takeover",
            botId: "bot-1",
            botName: "Bot One",
            runId: "run-1",
            descriptor: { tool: "browser:login", actionClass: "takeover", target: "portal.local" },
            payloadSha256: HEX_A,
            policyEpoch: 1,
            expiresAt: "2026-11-26T00:00:00Z",
            actions: [{ id: "t1", action: "take_control", label: "Take" }],
            source: "takeover_card",
          },
        ]}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Take" }));
    await waitFor(() => {
      const errorEl = screen.getByTestId("bots-dispatch-error");
      expect(errorEl.textContent).toBe("Failed to reach Nara server");
      expect(errorEl.textContent).not.toContain("Desk");
    });
  });

  it("refreshes E-Stop banner, roster, Needs you cards, detail, and P4.5 page viewer live on incoming WS bot_event messages", async () => {
    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    const baseClient = createMockClient();
    const liveClient = {
      ...baseClient,
      subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
        wsListener = onMessage;
        return () => {
          if (wsListener === onMessage) wsListener = null;
        };
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(liveClient, queryClient);

    let estopState = false;
    let estopEpoch = 1;
    let liveBots = [
      {
        botId: "bot-chief",
        slug: "chief-of-staff",
        displayName: "Chief of Staff",
        kind: "primary",
        role: "Operations Coordinator",
        soulSha256: HEX_A,
        autonomyLevel: 2,
        execTier: 1,
        policyEpoch: 1,
        state: "active",
      },
    ];
    let liveCards: BotCardItem[] = [];
    let liveLibrary: BotLibraryEntry[] = [
      {
        id: "page-daily-1",
        botId: "bot-chief",
        category: "pages",
        subtype: "bot_page",
        title: "Daily Ops Report",
        integrity: "SEALED",
        expectedSha256: HEX_A,
        observedSha256: HEX_A,
        updatedAt: 2000,
      },
    ];
    let liveDeliverables = [
      {
        deliverableId: "del-1",
        type: "pdf",
        receiptState: "pending_signoff",
      },
    ];
    let statusFetchCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        statusFetchCount += 1;
        return jsonResponse({
          estop: estopState,
          estopEpoch,
          runDriverRunning: true,
          classBEnabled: true,
          arbiterOwner: "bot",
          takeoverState: "AUTONOMOUS",
        });
      }
      if (path === "/api/bots") {
        return jsonResponse({ bots: liveBots });
      }
      if (path === "/api/bots/bot-chief") {
        return jsonResponse({
          bot: liveBots[0],
          currentRunId: "run-live-1",
          computerState: "bot_control",
          deliverables: liveDeliverables,
        });
      }
      if (path === "/api/bots/approvals") {
        return jsonResponse({ estop: estopState, approvals: [], cards: liveCards });
      }
      if (path === "/api/bots/packs") {
        return jsonResponse({ packs: [] });
      }
      if (path === "/api/bots/rooms") {
        return jsonResponse({ rooms: [] });
      }
      if (path === "/api/studios") {
        return jsonResponse({ studios: [] });
      }
      if (path === "/api/af/state") {
        return jsonResponse({ projects: [] });
      }
      if (path === "/api/bots/library" || path === "/api/bots/bot-chief/library") {
        return jsonResponse({ entries: liveLibrary, total: liveLibrary.length });
      }
      if (path === "/api/bots/bot-chief/worktrees") {
        return jsonResponse({ worktrees: [] });
      }
      if (path === "/api/bots/bot-chief/pages/page-daily-1/bundle") {
        return pageResponse(makeSampleBundle());
      }
      return jsonResponse({});
    });

    const emitWsBotEvent = (event: BotRealtimeEvent) => {
      act(() => {
        wsListener?.({ type: "bot_event", event });
      });
    };

    try {
      renderWithClient(<BotsPage routeBotId="bot-chief" />);

      await waitFor(() => {
        expect(wsListener).not.toBeNull();
        expect(screen.getByTestId("bots-status-bar").textContent).toContain("정상 동작 중");
        expect(screen.getByRole("heading", { name: "Chief of Staff" })).toBeTruthy();
      });

      fireEvent.click(screen.getByText("Daily Ops Report"));
      await waitFor(() => {
        expect(screen.getByTestId("bot-pages-viewer")).toBeTruthy();
      });

      estopState = true;
      estopEpoch = 2;
      emitWsBotEvent({
        type: "bot.estop_changed",
        payload: { active: true, estopEpoch: 2, channel: "mobile", reason: "remote_estop" },
        ts: "2026-11-25T12:00:00.000Z",
      });
      await waitFor(() => {
        expect(screen.getByTestId("bots-status-bar").textContent).toContain("전체 봇 멈춤 활성");
      });

      const fetchesAfterEstop = statusFetchCount;
      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 99,
              sessionId: null,
              type: "bot.estop_changed",
              payload: { active: true, estopEpoch: 2, channel: "mobile", reason: "remote_estop" },
              ts: "2026-11-25T12:00:00.000Z",
            },
          ],
        });
      });
      await Promise.resolve();
      expect(statusFetchCount).toBe(fetchesAfterEstop);

      liveBots = [
        ...liveBots,
        {
          botId: "bot-ops-2",
          slug: "ops-two",
          displayName: "Ops Two",
          kind: "specialist",
          role: "Billing Watch",
          soulSha256: HEX_B,
          autonomyLevel: 1,
          execTier: 1,
          policyEpoch: 1,
          state: "active",
        },
      ];
      emitWsBotEvent({
        type: "bot.updated",
        payload: {
          botId: "bot-ops-2",
          slug: "ops-two",
          displayName: "Ops Two",
          state: "active",
          policyEpoch: 1,
          action: "created",
        },
        ts: "2026-11-25T12:00:01.000Z",
      });
      await waitFor(() => {
        expect(screen.getByText("2")).toBeTruthy();
      });

      liveCards = [makeSampleCards()[0] as BotCardItem];
      emitWsBotEvent({
        type: "bot.approval_created",
        payload: {
          approvalId: "appr-1",
          botId: "bot-chief",
          runId: "run-1",
          actionClass: "send",
          policyEpoch: 3,
          expiresAt: "2026-11-26T00:00:00.000Z",
        },
        ts: "2026-11-25T12:00:02.000Z",
      });
      await waitFor(() => {
        expect(screen.getByTestId("bot-inline-approvals")).toBeTruthy();
        expect(screen.getByTestId("bot-card-card-appr-1")).toBeTruthy();
      });

      liveCards = [];
      emitWsBotEvent({
        type: "bot.approval_resolved",
        payload: {
          approvalId: "appr-1",
          botId: "bot-chief",
          runId: "run-1",
          status: "approved",
          channel: "desktop",
          resolvedBy: "local-human",
          policyEpoch: 3,
        },
        ts: "2026-11-25T12:00:03.000Z",
      });
      await waitFor(() => {
        expect(screen.queryByTestId("bot-card-card-appr-1")).toBeNull();
      });

      liveLibrary = [];
      emitWsBotEvent({
        type: "bot.page_updated",
        payload: {
          pageId: "page-daily-1",
          botId: "bot-chief",
          action: "revoked",
          visibility: "private",
          updatedAt: "2026-11-25T12:00:04.000Z",
        },
        ts: "2026-11-25T12:00:04.000Z",
      });
      await waitFor(() => {
        expect(screen.queryByTestId("bot-pages-viewer")).toBeNull();
      });

      liveDeliverables = [
        {
          deliverableId: "del-1",
          type: "pdf",
          receiptState: "sealed",
        },
      ];
      emitWsBotEvent({
        type: "bot.deliverable_sealed",
        payload: {
          deliverableId: "del-1",
          botId: "bot-chief",
          runId: "run-live-1",
          type: "pdf",
          artifactSha256: HEX_A,
          sealedSha256: HEX_B,
          sealedAt: "2026-11-25T12:00:05.000Z",
        },
        ts: "2026-11-25T12:00:05.000Z",
      });
      await waitFor(() => {
        expect(statusFetchCount).toBeGreaterThan(fetchesAfterEstop);
      });
    } finally {
      stopRealtime();
    }
  });

  it("keeps keyboard focus on the status menu summary when a remote bot.estop_changed swaps the menu", async () => {
    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    const baseClient = createMockClient();
    const liveClient = {
      ...baseClient,
      subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
        wsListener = onMessage;
        return () => {
          if (wsListener === onMessage) wsListener = null;
        };
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(liveClient, queryClient);
    let estopState = false;
    let estopEpoch = 1;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({
          estop: estopState,
          estopEpoch,
          runDriverRunning: true,
          classBEnabled: true,
          arbiterOwner: "bot",
          takeoverState: "AUTONOMOUS",
        });
      }
      if (path === "/api/bots") return jsonResponse({ bots: [] });
      if (path === "/api/bots/approvals") {
        return jsonResponse({ estop: estopState, approvals: [], cards: [] });
      }
      if (path === "/api/bots/packs") return jsonResponse({ packs: [] });
      if (path === "/api/bots/rooms") return jsonResponse({ rooms: [] });
      if (path === "/api/studios") return jsonResponse({ studios: [] });
      if (path === "/api/af/state") return jsonResponse({ projects: [] });
      if (path === "/api/bots/library") return jsonResponse({ entries: [], total: 0 });
      return jsonResponse({});
    });

    const emitEstop = (active: boolean, epoch: number) => {
      estopState = active;
      estopEpoch = epoch;
      act(() => {
        wsListener?.({
          type: "bot_event",
          event: {
            type: "bot.estop_changed",
            payload: { active, estopEpoch: epoch, channel: "mobile", reason: "remote_estop" },
            ts: `2026-12-16T12:00:0${epoch}.000Z`,
          },
        });
      });
    };

    try {
      renderWithClient(<BotsPage routeBotId="bot-chief" />);
      const statusBar = await waitFor(() => {
        expect(wsListener).not.toBeNull();
        const bar = screen.getByTestId("bots-status-bar");
        expect(bar.textContent).toContain("정상 동작 중");
        return bar;
      });

      const more = within(statusBar).getByLabelText("운영 상태 더보기");
      act(() => more.focus());
      expect(document.activeElement).toBe(more);

      emitEstop(true, 2);
      await waitFor(() => {
        expect(statusBar.textContent).toContain("전체 봇 멈춤 활성");
      });
      const diagnostics = within(statusBar).getByText("문제 해결 정보");
      expect(diagnostics.tagName).toBe("SUMMARY");
      expect(document.activeElement).toBe(diagnostics);

      emitEstop(false, 3);
      await waitFor(() => {
        expect(statusBar.textContent).toContain("정상 동작 중");
      });
      const restored = within(statusBar).getByLabelText("운영 상태 더보기");
      expect(restored).not.toBe(more);
      expect(document.activeElement).toBe(restored);

      const createBot = screen.getByTestId("open-create-bot-btn");
      act(() => createBot.focus());
      expect(document.activeElement).toBe(createBot);
      emitEstop(true, 4);
      await waitFor(() => {
        expect(statusBar.textContent).toContain("전체 봇 멈춤 활성");
      });
      expect(document.activeElement).not.toBe(within(statusBar).getByText("문제 해결 정보"));
      expect(document.activeElement).not.toBe(screen.getByTestId("estop-toggle-btn"));
    } finally {
      stopRealtime();
    }
  });

  it("wires BotsPage room composer stop button to POST /api/bots/rooms/:roomId/stop and refreshes room state", async () => {
    let roomRunning = true;
    const stopCalls: string[] = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const method = (init?.method ?? "GET").toUpperCase();

      if (url.endsWith("/api/bots/status")) {
        return jsonResponse({ estop: false, estopEpoch: 0, guaranteeGrade: "G1" });
      }
      if (url.endsWith("/api/bots")) {
        return jsonResponse({
          bots: [
            {
              botId: "bot-chief",
              slug: "chief",
              displayName: "Chief Bot",
              kind: "primary",
              role: "Coordinator",
              soulSha256: HEX_A,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (url.endsWith("/api/bots/rooms")) {
        return jsonResponse({
          rooms: [
            {
              roomId: "room-live-stop",
              name: "라이브 정지 룸",
              memberCount: 1,
              members: ["bot-chief"],
              activeChainStatus: roomRunning ? "running" : "idle",
              state: roomRunning ? "TURN_ACTIVE" : "IDLE",
              turnOwner: roomRunning ? "bot-chief" : null,
            },
          ],
        });
      }
      if (url.endsWith("/api/bots/rooms/room-live-stop/stop") && method === "POST") {
        stopCalls.push(url);
        roomRunning = false;
        return jsonResponse({
          room: {
            roomId: "room-live-stop",
            name: "라이브 정지 룸",
            memberCount: 1,
            members: ["bot-chief"],
            activeChainStatus: "idle",
            state: "IDLE",
          },
        });
      }
      if (url.endsWith("/api/bots/rooms/room-live-stop")) {
        return jsonResponse({
          room: {
            roomId: "room-live-stop",
            name: "라이브 정지 룸",
            memberCount: 1,
            members: ["bot-chief"],
            activeChainStatus: roomRunning ? "running" : "idle",
            state: roomRunning ? "TURN_ACTIVE" : "IDLE",
            turnOwner: roomRunning ? "bot-chief" : null,
            messages: [],
            ownerCards: [],
          },
        });
      }
      if (url.includes("/api/bots/")) {
        return jsonResponse({});
      }
      return jsonResponse({});
    });

    renderWithClient(<BotsPage routeRoomId="room-live-stop" />, createMockClient(), {
      withRouter: true,
    });

    const stopBtn = await screen.findByTestId("room-composer-stop-btn");
    const workingPanel = screen.getByTestId("room-working-panel");
    expect(within(workingPanel).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();

    fireEvent.click(stopBtn);
    await waitFor(() => {
      expect(stopCalls).toHaveLength(1);
    });
    await waitFor(() => {
      expect(screen.queryByTestId("room-composer-stop-btn")).toBeNull();
    });
  });

  it("keeps global estop off when one bot computer stream reports estop while keeping user_takeover redaction", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    let globalEstop = false;
    let statusFails = true;
    let chiefName = "Chief Bot";
    let heldStatus: Promise<void> | null = null;
    let heldReads = 0;
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => "blob:live/single-estop");
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});

    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    const baseClient = createMockClient();
    const liveClient = {
      ...baseClient,
      subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
        wsListener = onMessage;
        return () => {
          if (wsListener === onMessage) wsListener = null;
        };
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(liveClient, queryClient);

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        if (statusFails) return jsonResponse({ error: { code: "internal_error" } }, 500);
        const current = {
          estop: globalEstop,
          estopEpoch: globalEstop ? 2 : 1,
          runDriverRunning: true,
          classBEnabled: true,
          arbiterOwner: "bot",
          takeoverState: "AUTONOMOUS",
        };
        if (heldStatus) heldReads += 1;
        await heldStatus;
        return jsonResponse(current);
      }
      if (path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-chief",
              slug: "chief",
              displayName: chiefName,
              kind: "primary",
              role: "Coordinator",
              soulSha256: HEX_A,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
            {
              botId: "bot-other",
              slug: "other",
              displayName: "Other Bot",
              kind: "specialist",
              role: "Assistant",
              soulSha256: HEX_B,
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (path === "/api/bots/bot-chief") {
        return jsonResponse({
          bot: {
            botId: "bot-chief",
            slug: "chief",
            displayName: "Chief Bot",
            kind: "primary",
            role: "Coordinator",
            soulSha256: HEX_A,
            autonomyLevel: 1,
            execTier: 1,
            policyEpoch: 1,
            state: "active",
          },
          currentRunId: "run-1",
          computerState: "bot_control",
          ephemeralSessions: [],
          memoryNotes: [],
          guards: [],
          capabilities: [],
          routines: [],
        });
      }
      if (path === "/api/bots/approvals") return jsonResponse({ estop: false, cards: [] });
      if (path === "/api/bots/packs") return jsonResponse({ packs: [] });
      if (path === "/api/bots/rooms") return jsonResponse({ rooms: [] });
      if (path === "/api/studios") return jsonResponse({ studios: [] });
      if (path === "/api/af/state") return jsonResponse({ projects: [] });
      if (path === "/api/bots/library") return jsonResponse({ entries: [], total: 0 });
      return jsonResponse({});
    });

    try {
      renderWithClient(<BotsPage routeBotId="bot-chief" />);
      await waitFor(() => expect(wsListener).not.toBeNull());
      fireEvent.click(await screen.findByTestId("live-computer-toggle-btn"));
      const statusBar = await screen.findByTestId("bots-status-bar");
      await waitFor(() => {
        expect(FakeEventSource.instances).toHaveLength(1);
      });
      const stream = FakeEventSource.instances[0] as FakeEventSource;
      await act(async () => {
        stream.emit("status", {
          type: "status",
          botId: "bot-chief",
          computerState: "estopped",
          takeoverState: "idle",
          arbiterOwner: null,
          estop: true,
        });
      });
      expect(statusBar.textContent).not.toContain("정상 동작 중");
      expect(statusBar.textContent).not.toContain("전체 봇 멈춤 활성");

      statusFails = false;
      fireEvent.focus(window);
      await waitFor(() => expect(statusBar.textContent).toContain("정상 동작 중"));

      stream.emit("open");
      stream.emit("frame", {
        type: "frame",
        botId: "bot-chief",
        seq: 1,
        capturedAt: 1000,
        mimeType: "image/png",
        dataBase64: "iVBORw0KGgo=",
        width: 640,
        height: 480,
        url: "https://example.com",
        redacted: false,
        computerState: "bot_control",
      });
      await waitFor(() => {
        expect(
          within(screen.getByTestId("live-computer-frame-panel")).getByRole("img", {
            name: /Live computer frame for/,
          }),
        ).toBeTruthy();
      });

      stream.emit("status", {
        type: "status",
        botId: "bot-chief",
        computerState: "estopped",
        takeoverState: "idle",
        arbiterOwner: null,
        estop: true,
      });
      await act(async () => {
        await Promise.resolve();
      });
      expect(statusBar.textContent).toContain("정상 동작 중");
      expect(statusBar.textContent).not.toContain("전체 봇 멈춤 활성");
      expect(screen.queryByTestId("stop-reason-estop")).toBeNull();

      stream.emit("status", {
        type: "status",
        botId: "bot-chief",
        computerState: "user_takeover",
        takeoverState: "user_takeover",
        arbiterOwner: "user",
        estop: true,
      });
      await waitFor(() => {
        const framePanel = screen.getByTestId("live-computer-frame-panel");
        expect(within(framePanel).queryByRole("img")).toBeNull();
        expect(framePanel.textContent).toContain("직접 제어 중 · 화면 관측이 가려졌습니다");
      });
      expect(statusBar.textContent).toContain("정상 동작 중");
      expect(statusBar.textContent).not.toContain("전체 봇 멈춤 활성");

      chiefName = "Chief Bot 2";
      let releaseStatus = () => {};
      heldStatus = new Promise((resolve) => {
        releaseStatus = resolve;
      });
      fireEvent.focus(window);
      await waitFor(() => expect(heldReads).toBe(1));
      globalEstop = true;
      act(() => {
        wsListener?.({
          type: "bot_event",
          event: {
            type: "bot.estop_changed",
            payload: { active: true, estopEpoch: 2, channel: "desktop", reason: "owner_estop" },
            ts: "2026-12-25T10:00:00.000Z",
          },
        });
      });
      await waitFor(() => {
        expect(statusBar.textContent).toContain("전체 봇 멈춤 활성");
      });
      await act(async () => releaseStatus());
      await waitFor(() => expect(document.body.textContent).toContain("Chief Bot 2"));
      expect(statusBar.textContent).toContain("전체 봇 멈춤 활성");
      fireEvent.click(screen.getByTestId("bot-back-to-list-btn"));
      expect((screen.getByTestId("open-create-bot-btn") as HTMLButtonElement).disabled).toBe(true);
    } finally {
      stopRealtime();
    }
  });

  it("refreshes the room list when room.updated arrives for a non-selected room", async () => {
    const rooms = [
      {
        roomId: "room-selected",
        name: "현재 방",
        memberCount: 1,
        members: ["bot-chief"],
        activeChainStatus: "idle",
        state: "IDLE",
      },
    ];
    let roomListFetches = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith("/api/bots/status")) {
        return jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true });
      }
      if (url.endsWith("/api/bots")) {
        return jsonResponse({
          bots: [{ botId: "bot-chief", displayName: "Chief", state: "active", role: "chief" }],
        });
      }
      if (url.endsWith("/api/bots/rooms")) {
        roomListFetches += 1;
        return jsonResponse({ rooms: [...rooms] });
      }
      if (url.endsWith("/api/bots/rooms/room-selected")) {
        return jsonResponse({
          room: {
            roomId: "room-selected",
            name: "현재 방",
            memberCount: 1,
            members: ["bot-chief"],
            activeChainStatus: "idle",
            state: "IDLE",
            messages: [],
            ownerCards: [],
          },
        });
      }
      return jsonResponse({});
    });

    const { snapshot, client, push } = await (async () => {
      const { liveClient } = await import("./support/realtime");
      return liveClient();
    })();
    const { queryClient } = renderWithClient(<BotsPage routeRoomId="room-selected" />, client, {
      withRouter: true,
    });
    const stop = startRealtime(client, queryClient);
    try {
      await waitFor(() => expect(roomListFetches).toBeGreaterThanOrEqual(1));
      const before = roomListFetches;

      rooms.push({
        roomId: "room-other",
        name: "다른 기기 새 방",
        memberCount: 1,
        members: ["bot-chief"],
        activeChainStatus: "idle",
        state: "IDLE",
      });

      await act(async () => {
        push({
          type: "events",
          events: [
            {
              seq: snapshot.seq + 1,
              sessionId: null,
              ts: snapshot.generatedAt,
              type: "room.updated",
              payload: { roomId: "room-other", turnSeq: 1 },
            },
          ],
        });
      });

      await waitFor(() => {
        expect(roomListFetches).toBeGreaterThan(before);
      });
    } finally {
      stop();
    }
  });

  it("resets RoutineEditor draft when switching from Bot A to Bot B so Bot A values cannot be saved to Bot B", async () => {
    const routinePosts: Array<{ path: string; body: unknown }> = [];
    const botA = {
      botId: "bot-alpha",
      slug: "alpha",
      displayName: "Alpha Bot",
      kind: "primary",
      role: "Alpha Role",
      soulSha256: HEX_A,
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };
    const botB = {
      botId: "bot-beta",
      slug: "beta",
      displayName: "Beta Bot",
      kind: "specialist",
      role: "Beta Role",
      soulSha256: HEX_B,
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const path = new URL(url, "http://127.0.0.1:4317").pathname;
      const method = (init?.method ?? "GET").toUpperCase();
      if (method === "POST" && path.endsWith("/routines")) {
        const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : null;
        routinePosts.push({ path, body });
        return jsonResponse({
          routine: {
            routineId: "rt-created",
            title: "created",
            paused: true,
            cron: "0 9 * * *",
            timezone: "Asia/Seoul",
          },
        });
      }
      if (path === "/api/bots/status") {
        return jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true });
      }
      if (path === "/api/bots") return jsonResponse({ bots: [botA, botB] });
      if (path === "/api/bots/bot-alpha") return jsonResponse({ bot: botA, routines: [] });
      if (path === "/api/bots/bot-beta") return jsonResponse({ bot: botB, routines: [] });
      if (path === "/api/bots/approvals") {
        return jsonResponse({ estop: false, approvals: [], cards: [] });
      }
      if (path === "/api/bots/packs") return jsonResponse({ packs: [] });
      if (path === "/api/bots/rooms") return jsonResponse({ rooms: [] });
      if (path === "/api/studios") return jsonResponse({ studios: [] });
      if (path === "/api/af/state") return jsonResponse({ projects: [] });
      if (path.endsWith("/library")) return jsonResponse({ entries: [], total: 0 });
      if (path.endsWith("/messages")) {
        return jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null });
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return jsonResponse({ runs: [], blocks: [] });
      }
      return jsonResponse({});
    });

    const { rerender } = render(
      <ClientWrapper>
        <BotsPage routeBotId="bot-alpha" />
      </ClientWrapper>,
    );

    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Alpha Bot" })).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    const alphaTitleInput = screen.getByTestId("routine-title-input") as HTMLInputElement;
    fireEvent.change(alphaTitleInput, { target: { value: "Alpha Morning Check" } });
    expect(alphaTitleInput.value).toBe("Alpha Morning Check");

    rerender(
      <ClientWrapper>
        <BotsPage routeBotId="bot-beta" />
      </ClientWrapper>,
    );

    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Beta Bot" })).toBeTruthy();
    });

    expect(screen.queryByTestId("routine-creator-panel")).toBeNull();
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    const betaTitleInput = screen.getByTestId("routine-title-input") as HTMLInputElement;
    expect(betaTitleInput.value).toBe("");

    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await Promise.resolve();
    expect(routinePosts).toHaveLength(0);
  });

  it("closes BotBrowserCard screenshot lightbox when switching from Bot A to Bot B", async () => {
    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    const baseClient = createMockClient();
    const liveClient = {
      ...baseClient,
      subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
        wsListener = onMessage;
        return () => {
          if (wsListener === onMessage) wsListener = null;
        };
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(liveClient, queryClient);

    const botA = {
      botId: "bot-alpha",
      slug: "alpha",
      displayName: "Alpha Bot",
      kind: "primary",
      role: "Alpha Role",
      soulSha256: HEX_A,
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };
    const botB = {
      botId: "bot-beta",
      slug: "beta",
      displayName: "Beta Bot",
      kind: "specialist",
      role: "Beta Role",
      soulSha256: HEX_B,
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const path = new URL(url, "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true });
      }
      if (path === "/api/bots") return jsonResponse({ bots: [botA, botB] });
      if (path === "/api/bots/bot-alpha") return jsonResponse({ bot: botA });
      if (path === "/api/bots/bot-beta") return jsonResponse({ bot: botB });
      if (path === "/api/bots/approvals") {
        return jsonResponse({ estop: false, approvals: [], cards: [] });
      }
      if (path === "/api/bots/packs") return jsonResponse({ packs: [] });
      if (path === "/api/bots/rooms") return jsonResponse({ rooms: [] });
      if (path === "/api/studios") return jsonResponse({ studios: [] });
      if (path === "/api/af/state") return jsonResponse({ projects: [] });
      if (path.endsWith("/library")) return jsonResponse({ entries: [], total: 0 });
      if (path.endsWith("/messages")) {
        return jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null });
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return jsonResponse({ runs: [], blocks: [] });
      }
      return jsonResponse({});
    });

    try {
      const { rerender } = render(
        <ClientWrapper>
          <BotsPage routeBotId="bot-alpha" />
        </ClientWrapper>,
      );

      await waitFor(() => {
        expect(wsListener).not.toBeNull();
        expect(screen.getByRole("heading", { name: "Alpha Bot" })).toBeTruthy();
      });

      act(() => {
        wsListener?.({
          type: "bot_event",
          event: {
            type: "bot.browser.screenshot",
            payload: {
              botId: "bot-alpha",
              artifactId: "shot-alpha-1",
              url: "https://example.com/alpha",
              origin: "https://example.com",
              width: 1280,
              height: 720,
              redacted: false,
              capturedAt: "2026-12-25T10:00:00.000Z",
            },
            ts: "2026-12-25T10:00:00.000Z",
          },
        });
        wsListener?.({
          type: "bot_event",
          event: {
            type: "bot.browser.screenshot",
            payload: {
              botId: "bot-beta",
              artifactId: "shot-beta-1",
              url: "https://example.com/beta",
              origin: "https://example.com",
              width: 1280,
              height: 720,
              redacted: false,
              capturedAt: "2026-12-25T10:00:01.000Z",
            },
            ts: "2026-12-25T10:00:01.000Z",
          },
        });
      });

      const trigger = await screen.findByTestId("bot-browser-screenshot-trigger");
      fireEvent.click(trigger);
      expect(screen.getByTestId("bot-browser-screenshot-lightbox")).toBeTruthy();

      rerender(
        <ClientWrapper>
          <BotsPage routeBotId="bot-beta" />
        </ClientWrapper>,
      );

      await waitFor(() => {
        expect(screen.getByRole("heading", { name: "Beta Bot" })).toBeTruthy();
      });
      expect(screen.queryByTestId("bot-browser-screenshot-lightbox")).toBeNull();
    } finally {
      stopRealtime();
    }
  });

  it("does not display Bot A late save failure on Bot B after switching while save is in flight", async () => {
    let resolveAlphaSave!: (res: Response) => void;
    const alphaSavePromise = new Promise<Response>((resolve) => {
      resolveAlphaSave = resolve;
    });
    const savePaths: string[] = [];

    const botA = {
      botId: "bot-alpha",
      slug: "alpha",
      displayName: "Alpha Bot",
      kind: "primary",
      role: "Alpha Role",
      soulSha256: HEX_A,
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };
    const botB = {
      botId: "bot-beta",
      slug: "beta",
      displayName: "Beta Bot",
      kind: "specialist",
      role: "Beta Role",
      soulSha256: HEX_B,
      autonomyLevel: 1,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    };

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const path = new URL(url, "http://127.0.0.1:4317").pathname;
      const method = (init?.method ?? "GET").toUpperCase();
      if (method === "POST" && path === "/api/bots/bot-alpha/routines") {
        savePaths.push(path);
        return alphaSavePromise;
      }
      if (path === "/api/bots/status") {
        return Promise.resolve(
          jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true }),
        );
      }
      if (path === "/api/bots") return Promise.resolve(jsonResponse({ bots: [botA, botB] }));
      if (path === "/api/bots/bot-alpha")
        return Promise.resolve(jsonResponse({ bot: botA, routines: [] }));
      if (path === "/api/bots/bot-beta")
        return Promise.resolve(jsonResponse({ bot: botB, routines: [] }));
      if (path === "/api/bots/approvals") {
        return Promise.resolve(jsonResponse({ estop: false, approvals: [], cards: [] }));
      }
      if (path === "/api/bots/packs") return Promise.resolve(jsonResponse({ packs: [] }));
      if (path === "/api/bots/rooms") return Promise.resolve(jsonResponse({ rooms: [] }));
      if (path === "/api/studios") return Promise.resolve(jsonResponse({ studios: [] }));
      if (path === "/api/af/state") return Promise.resolve(jsonResponse({ projects: [] }));
      if (path.endsWith("/library"))
        return Promise.resolve(jsonResponse({ entries: [], total: 0 }));
      if (path.endsWith("/messages")) {
        return Promise.resolve(jsonResponse({ messages: [], hasMore: false, nextBeforeSeq: null }));
      }
      if (path.endsWith("/runs") || path.endsWith("/genui")) {
        return Promise.resolve(jsonResponse({ runs: [], blocks: [] }));
      }
      return Promise.resolve(jsonResponse({}));
    });

    const { rerender } = render(
      <ClientWrapper>
        <BotsPage routeBotId="bot-alpha" />
      </ClientWrapper>,
    );

    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Alpha Bot" })).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    fireEvent.change(screen.getByTestId("routine-title-input"), {
      target: { value: "Alpha In-Flight Routine" },
    });
    fireEvent.click(screen.getByTestId("routine-save-btn"));

    await waitFor(() => {
      expect(savePaths).toEqual(["/api/bots/bot-alpha/routines"]);
    });

    rerender(
      <ClientWrapper>
        <BotsPage routeBotId="bot-beta" />
      </ClientWrapper>,
    );

    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Beta Bot" })).toBeTruthy();
    });

    await act(async () => {
      resolveAlphaSave(jsonResponse({ error: { message: "Alpha routine save failed" } }, 500));
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    expect(screen.queryByText(/Alpha routine save failed/)).toBeNull();
    expect(within(screen.getByTestId("inspector-panel-routines")).queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
  });

  it("recovers from /api/bots load error via retry without mounting BotWorkspace", async () => {
    let botsMode: "error" | "empty" = "error";
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots") {
        if (botsMode === "error") {
          return jsonResponse({ error: { message: "저장소를 읽지 못했어요" } }, 503);
        }
        return jsonResponse({ bots: [] });
      }
      if (path === "/api/bots/status") {
        return jsonResponse({
          estop: false,
          estopEpoch: 1,
          runDriverRunning: true,
          classBEnabled: false,
        });
      }
      return jsonResponse({ bots: [], cards: [], packs: [], rooms: [], library: [] });
    });

    renderWithClient(<BotsPage />);
    const errorBanner = await screen.findByTestId("bots-load-error");
    expect(errorBanner.textContent).toContain("저장소를 읽지 못했어요");
    expect(screen.queryByTestId("bot-workspace")).toBeNull();

    botsMode = "empty";
    fireEvent.click(screen.getByTestId("bots-retry-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("bots-load-error")).toBeNull();
      expect(screen.getByTestId("bot-empty-state")).toBeTruthy();
    });
  });

  it("guards double-click resume and disables resume/create actions when viewOnly is active", async () => {
    const patchGate = Promise.withResolvers<Response>();
    const patchCalls: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (init?.method === "PATCH" && path.startsWith("/api/bots/")) {
        patchCalls.push(path);
        return patchGate.promise;
      }
      return Promise.resolve(jsonResponse({}));
    });

    const pausedBot = {
      botId: "paused-1",
      name: "멈춘 봇",
      role: "일상을 정리해요",
      isPrimary: false,
      status: "paused" as const,
      autonomyLevel: 0 as const,
      soulSha256: HEX_A,
      modelLabel: "future-provider-x / model-9",
      harnessLabel: "tier-1",
      currentRunId: null,
      ephemeralSessions: [],
      computerState: "idle" as const,
      memoryNotes: [],
      guards: [],
      capabilities: [],
      routines: [],
      deliverables: [],
      vaultCredentialRefs: [],
      usageSummary: { tokens24h: 0, costUsd24h: 0 },
    };

    try {
      renderWithClient(<BotsPage initialBots={[pausedBot]} />);
      const resumeBtn = screen.getByTestId("bots-attention-resume-paused-1");
      fireEvent.click(resumeBtn);
      fireEvent.click(resumeBtn);
      expect(patchCalls).toEqual(["/api/bots/paused-1"]);
      patchGate.resolve(
        jsonResponse({
          bot: {
            botId: "paused-1",
            slug: "paused-1",
            displayName: "멈춘 봇",
            kind: "specialist",
            role: "일상을 정리해요",
            soulSha256: HEX_A,
            autonomyLevel: 0,
            execTier: 1,
            policyEpoch: 1,
            state: "active",
          },
        }),
      );

      cleanup();
      useConnectionStore.setState({ viewOnly: true });
      renderWithClient(<BotsPage initialBots={[pausedBot]} />);
      expect(
        (screen.getByTestId("bots-attention-resume-paused-1") as HTMLButtonElement).disabled,
      ).toBe(true);
      expect((screen.getByTestId("open-create-bot-btn") as HTMLButtonElement).disabled).toBe(true);
      expect((screen.getByTestId("open-create-room-btn") as HTMLButtonElement).disabled).toBe(true);
    } finally {
      useConnectionStore.setState({ viewOnly: false });
    }
  });
});
