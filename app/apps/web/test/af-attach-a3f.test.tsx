import {
  AF_INBOX_READ_ONLY_CODE,
  type AfAttachState,
  type AfProjectState,
  InboxItem,
  type Snapshot,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  extractAttachRetryTarget,
  findCardAttachBlocked,
  formatAttachBlockedReason,
} from "@/components/af/af-attach";
import { AfCardList } from "@/components/af/af-card-list";
import { InboxActions } from "@/components/inbox/inbox-actions";
import { INBOX_KIND_SPEC, InboxEntry } from "@/components/inbox/inbox-entry";
import { RunFailedActions } from "@/components/inbox/run-failed-actions";
import { AmbientTopBar } from "@/components/shell/ambient-bar";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { groupInbox, inboxCounts } from "@/lib/inbox";
import { InboxPage } from "@/routes/inbox";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PROJECT_ID = "proj-1";

function makeAfInboxItem(
  overrides: Partial<InboxItem> & { id: string; kind: InboxItem["kind"] },
): InboxItem {
  return InboxItem.parse({
    status: "open",
    priority: "high",
    notify: overrides.kind === "attach_failed" ? "failure" : "needs_you",
    title: "워커 연결이 멈췄습니다",
    body: "진전 없는 턴이 이어졌습니다.",
    projectId: PROJECT_ID,
    sessionId: null,
    threadId: null,
    itemId: null,
    requestId: null,
    issue: null,
    pr: null,
    automationRunId: null,
    attempts: 5,
    createdAt: "2026-12-06T01:00:00.000Z",
    updatedAt: "2026-12-06T01:05:00.000Z",
    resolvedAt: null,
    resolution: null,
    ...overrides,
  });
}

async function buildSnapshot(opts: {
  inbox?: InboxItem[];
  projectState?: AfProjectState;
  attach?: AfAttachState;
}): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  const projectState: AfProjectState = opts.projectState ?? {
    id: PROJECT_ID,
    path: "/repos/proj-1",
    cards: [],
    runs: [],
  };
  return {
    ...base,
    inbox: opts.inbox ?? [],
    af: {
      projects: [projectState],
      cards: projectState.cards,
      runs: projectState.runs,
      ...(opts.attach !== undefined ? { attach: opts.attach } : {}),
    },
  };
}

afterEach(() => {
  act(() => useLocaleStore.getState().setLanguage("en"));
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("A3f attach_stalled inbox grouping and badge parity", () => {
  it("groups attach_stalled items and matches sidebar, ambient bar, and /inbox counts", async () => {
    const stalled = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card-stalled:attach_stalled`,
      kind: "attach_stalled",
      notify: "needs_you",
      resolution: {
        af: {
          project: PROJECT_ID,
          cardKey: "card-stalled",
          run: "run-1",
          attempt: { task: "t1", n: 2 },
          waitingKind: null,
          cardState: "IDLE",
          turns: 5,
        },
      },
    });
    const approval = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card-2:approval`,
      kind: "approval",
      notify: "needs_you",
      title: "승인 요청",
      resolution: {
        af: {
          op: "act",
          body: { project: PROJECT_ID, run_id: "run-2", action_key: "k1" },
          action: { op: "approve", label: "승인" },
        },
      },
    });

    const groups = groupInbox([stalled, approval], "all");
    expect(groups.map((g) => g.id)).toEqual(["approval", "attach_stalled"]);
    expect(groupInbox([stalled], "problems")).toMatchObject([
      { id: "attach_stalled", items: [stalled] },
    ]);
    expect(inboxCounts([stalled, approval], 0)).toEqual({
      all: 2,
      asks: 1,
      reviews: 0,
      problems: 1,
    });

    expect(INBOX_KIND_SPEC.attach_stalled.tone).toBe("needs");
    expect(INBOX_KIND_SPEC.attach_stalled.opensOn.trim().length).toBeGreaterThan(0);
    expect(INBOX_KIND_SPEC.attach_stalled.resolvesVia.trim().length).toBeGreaterThan(0);

    const snapshot = await buildSnapshot({ inbox: [stalled, approval] });
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => snapshot,
      listConflicts: async () => [],
    };

    const view = renderWithClient(
      <>
        <Sidebar width={260} enableLiveBots={false} />
        <AmbientTopBar enableLiveEstopStatus={false} />
        <InboxPage />
      </>,
      client,
      { withRouter: true },
    );

    const sidebarBadge = await screen.findByTestId("sidebar-inbox-total-badge");
    const ambientBadge = await screen.findByTestId("ambient-needs-you");
    const renderedStalled = await screen.findByTestId(`af-inbox-entry-${stalled.id}`);
    expect(renderedStalled).toBeTruthy();

    const listEntries = view.container.querySelectorAll("article[data-kind]");
    expect(Number(sidebarBadge.textContent?.trim())).toBe(listEntries.length);
    expect(ambientBadge.textContent).toContain(String(listEntries.length));
    expect(listEntries.length).toBe(2);
    expect(screen.getByText(/Stalled worker attachments · 1/)).toBeTruthy();

    act(() => useLocaleStore.getState().setLanguage("ko"));
    expect(await screen.findByText(/워커 연결 멈춤 · 1/)).toBeTruthy();
  });
});

describe("A3f re-attach button and read-only af inbox guards", () => {
  it("calls POST /api/af/attach/retry for attach_stalled and attach_failed, displays cleared[], and never calls inbox resolve/retry", async () => {
    const stalled = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card-stalled:attach_stalled`,
      kind: "attach_stalled",
      notify: "needs_you",
      resolution: {
        af: {
          project: PROJECT_ID,
          cardKey: "card-stalled",
          run: "run-1",
          attempt: { task: "t1", n: 2 },
          waitingKind: null,
          cardState: "IDLE",
          turns: 5,
        },
      },
    });
    const failed = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card-failed:attach_failed`,
      kind: "attach_failed",
      notify: "failure",
      title: "워커 연결 실패",
      resolution: {
        af: {
          project: PROJECT_ID,
          cardKey: "card-failed",
          run: "run-2",
          exitCode: 1,
          stderrTail: "boom",
          backoffUntil: "2026-12-06T01:10:00.000Z",
        },
      },
    });
    const otherAf = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card-other:approval`,
      kind: "approval",
      notify: "needs_you",
      title: "승인 요청",
      resolution: {
        af: {
          op: "act",
          body: { project: PROJECT_ID, run_id: "run-3", action_key: "k1" },
          action: { op: "approve", label: "승인" },
        },
      },
    });

    const snapshot = await buildSnapshot({ inbox: [stalled, failed, otherAf] });
    const calls: { url: string; method: string; body: unknown }[] = [];
    let retryCount = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
        const url =
          typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
        const method = init?.method ?? "GET";
        const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/snapshot")) {
          return Response.json(snapshot);
        }
        if (url.endsWith("/api/af/attach/retry")) {
          retryCount += 1;
          if (body?.card === "card-stalled") {
            return Response.json({ ok: true, cleared: ["stalled"] });
          }
          if (retryCount === 2) {
            return Response.json({ ok: true, cleared: ["backoff"] });
          }
          return Response.json({ ok: true, cleared: [] });
        }
        return Response.json({ ok: true });
      }),
    );

    const client = createHttpClient("http://desk");
    renderWithClient(
      <>
        <InboxEntry item={stalled} />
        <InboxEntry item={failed} />
        <InboxEntry item={otherAf} />
      </>,
      client,
      { withRouter: true },
    );

    const stalledCard = within(await screen.findByTestId(`af-inbox-entry-${stalled.id}`));
    const failedCard = within(screen.getByTestId(`af-inbox-entry-${failed.id}`));
    const otherCard = within(screen.getByTestId(`af-inbox-entry-${otherAf.id}`));

    expect(otherCard.queryByTestId("af-inbox-attach-retry")).toBeNull();

    fireEvent.click(stalledCard.getByTestId("af-inbox-attach-retry"));
    await waitFor(() => {
      const result = stalledCard.getByTestId("af-attach-retry-result");
      expect(result.getAttribute("data-cleared")).toBe("stalled");
      expect(result.textContent).toContain("정체 멈춤");
    });

    fireEvent.click(failedCard.getByTestId("af-inbox-attach-retry"));
    await waitFor(() => {
      const result = failedCard.getByTestId("af-attach-retry-result");
      expect(result.getAttribute("data-cleared")).toBe("backoff");
      expect(result.textContent).toContain("재시도 대기");
    });

    fireEvent.click(failedCard.getByTestId("af-inbox-attach-retry"));
    await waitFor(() => {
      const result = failedCard.getByTestId("af-attach-retry-result");
      expect(result.getAttribute("data-cleared")).toBe("");
      expect(result.textContent).toContain("해제할 제한이 없었습니다");
    });

    const retryCalls = calls.filter((c) => c.url === "http://desk/api/af/attach/retry");
    expect(retryCalls).toEqual([
      {
        url: "http://desk/api/af/attach/retry",
        method: "POST",
        body: { project: PROJECT_ID, card: "card-stalled" },
      },
      {
        url: "http://desk/api/af/attach/retry",
        method: "POST",
        body: { project: PROJECT_ID, card: "card-failed" },
      },
      {
        url: "http://desk/api/af/attach/retry",
        method: "POST",
        body: { project: PROJECT_ID, card: "card-failed" },
      },
    ]);
    expect(calls.some((c) => c.url.includes("/api/inbox/") && c.url.endsWith("/resolve"))).toBe(
      false,
    );
    expect(calls.some((c) => c.url.includes("/api/inbox/") && c.url.endsWith("/retry"))).toBe(
      false,
    );
  });

  it("handles 409 af_inbox_read_only and other retry errors with existing error UI", async () => {
    const toastError = vi.spyOn(toast, "error");
    const stalled = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card-err:attach_stalled`,
      kind: "attach_stalled",
      resolution: {
        af: {
          project: PROJECT_ID,
          cardKey: "card-err",
          run: "run-1",
        },
      },
    });
    const snapshot = await buildSnapshot({ inbox: [stalled] });
    let attempt = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url =
          typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
        if (url.endsWith("/api/snapshot")) {
          return Response.json(snapshot);
        }
        attempt += 1;
        if (attempt === 1) {
          return Response.json(
            {
              error: {
                code: AF_INBOX_READ_ONLY_CODE,
                message: "af inbox item is read-only",
              },
            },
            { status: 409 },
          );
        }
        return Response.json(
          {
            error: {
              code: "attach_loop_not_running",
              message: "attach loop is stopped",
            },
          },
          { status: 409 },
        );
      }),
    );

    renderWithClient(<InboxEntry item={stalled} />, createHttpClient("http://desk"), {
      withRouter: true,
    });

    const card = within(await screen.findByTestId(`af-inbox-entry-${stalled.id}`));
    fireEvent.click(card.getByTestId("af-inbox-attach-retry"));
    await waitFor(() => {
      const alert = card.getByTestId("af-attach-retry-error");
      expect(alert.textContent).toContain("읽기 전용 작업 항목입니다");
      expect(alert.textContent).toContain("af inbox item is read-only");
    });
    expect(toastError).toHaveBeenCalledWith(
      "읽기 전용 작업 항목입니다",
      expect.objectContaining({ description: "af inbox item is read-only" }),
    );

    fireEvent.click(card.getByTestId("af-inbox-attach-retry"));
    await waitFor(() => {
      const alert = card.getByTestId("af-attach-retry-error");
      expect(alert.textContent).toContain("붙이기 루프가 실행 중이 아닙니다");
      expect(alert.textContent).toContain("attach loop is stopped");
    });
  });

  it("renders no resolve or retry controls in InboxActions and RunFailedActions for af: items", async () => {
    const afRunFailed = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card:1:run_failed`,
      kind: "run_failed",
      notify: "failure",
    });
    const afAttachStalled = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card:2:attach_stalled`,
      kind: "attach_stalled",
      notify: "needs_you",
    });
    const afMessage = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card:3:message`,
      kind: "message",
      notify: "needs_you",
    });
    const base = createMockClient();
    const resolveInbox = vi.spyOn(base, "resolveInbox");
    const retryInbox = vi.spyOn(base, "retryInbox");

    renderWithClient(
      <div data-testid="af-actions-probe">
        <InboxActions item={afAttachStalled} />
        <InboxActions item={afMessage} />
        <InboxActions item={afRunFailed} />
        <RunFailedActions
          item={afRunFailed}
          busy={false}
          dismissButton={<button type="button">Dismiss</button>}
        />
      </div>,
      base,
      { withRouter: true },
    );

    const probe = await screen.findByTestId("af-actions-probe");
    expect(probe.textContent).toBe("");
    expect(probe.querySelectorAll("button").length).toBe(0);
    expect(resolveInbox).not.toHaveBeenCalled();
    expect(retryInbox).not.toHaveBeenCalled();
  });

  it("requires resolution.af project and cardKey without falling back to id parsing", () => {
    const missingPayload = makeAfInboxItem({
      id: `af:${PROJECT_ID}:card:stalled:attach_stalled`,
      kind: "attach_stalled",
      resolution: null,
    });
    expect(extractAttachRetryTarget(missingPayload)).toBeNull();
  });
});

describe("A3f board card attach blocked reason line", () => {
  it("matches card key, raw origin, and stripped origin, and formats backed_off until", () => {
    const attach: AfAttachState = {
      running: true,
      host_id: "host-1",
      reason: null,
      active_runs: [],
      blocked: [
        {
          project: PROJECT_ID,
          card: "card:raw-origin",
          run: "run-1",
          code: "backed_off",
          until: "2026-12-06T01:10:00.000Z",
          count: 3,
          inbox_id: `af:${PROJECT_ID}:card:raw-origin:attach_failed`,
        },
        {
          project: PROJECT_ID,
          card: "stripped-only",
          run: "run-2",
          code: "stalled",
          until: null,
          count: 5,
          inbox_id: `af:${PROJECT_ID}:stripped-only:attach_stalled`,
        },
      ],
    };

    const byKeyAndOrigin = findCardAttachBlocked(attach, PROJECT_ID, {
      key: "card:raw-origin",
      origin: "card:raw-origin",
    });
    expect(byKeyAndOrigin?.code).toBe("backed_off");

    const byRawOrigin = findCardAttachBlocked(attach, PROJECT_ID, {
      key: "raw-origin",
      origin: "card:raw-origin",
    });
    expect(byRawOrigin?.card).toBe("card:raw-origin");

    const byStrippedOrigin = findCardAttachBlocked(attach, PROJECT_ID, {
      key: "card:stripped-only",
      origin: "card:stripped-only",
    });
    expect(byStrippedOrigin?.card).toBe("stripped-only");

    expect(byRawOrigin).toBeDefined();
    const formatted = formatAttachBlockedReason(
      byRawOrigin as NonNullable<typeof byRawOrigin>,
      "ko",
      Date.parse("2026-12-06T01:05:00.000Z"),
    );
    expect(formatted).toContain("3회");
    expect(formatted).toContain("5분 뒤");
    expect(formatted).not.toContain("2026-12-06T01:10:00.000Z");
  });

  it("renders blocked reason lines when snapshot.af.attach is present and hides them when attach is absent", async () => {
    const projectState: AfProjectState = {
      id: PROJECT_ID,
      path: "/repos/proj-1",
      cards: [
        { key: "card:stalled", origin: "card:stalled", run: "run-1", card_state: "IDLE" },
        { key: "card:unknown", origin: "card:unknown", run: "run-2", card_state: "IDLE" },
        { key: "card:clear", origin: "card:clear", run: "run-3", card_state: "WORKING" },
      ],
      runs: [],
    };

    const withAttach = await buildSnapshot({
      projectState,
      attach: {
        running: true,
        host_id: "host-1",
        reason: null,
        active_runs: ["run-3"],
        blocked: [
          {
            project: PROJECT_ID,
            card: "card:stalled",
            run: "run-1",
            code: "stalled",
            until: null,
            count: 5,
            inbox_id: `af:${PROJECT_ID}:card:stalled:attach_stalled`,
          },
          {
            project: PROJECT_ID,
            card: "card:unknown",
            run: "run-2",
            code: "future_unknown_code",
            until: null,
            count: null,
            inbox_id: null,
          },
        ],
      },
    });

    useLocaleStore.setState({ language: "ko" });
    const base = createMockClient();
    const firstRender = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      { ...base, getSnapshot: async () => withAttach },
      { withRouter: true },
    );

    const stalledCard = within(await screen.findByTestId("af-card-card:stalled"));
    const stalledReason = stalledCard.getByTestId("af-card-attach-blocked");
    expect(stalledReason.getAttribute("data-attach-code")).toBe("stalled");
    expect(stalledReason.textContent).toContain("5턴");

    const unknownCard = within(screen.getByTestId("af-card-card:unknown"));
    const unknownReason = unknownCard.getByTestId("af-card-attach-blocked");
    expect(unknownReason.getAttribute("data-attach-code")).toBe("future_unknown_code");
    expect(unknownReason.textContent).toContain("붙이지 못함");

    const clearCard = within(screen.getByTestId("af-card-card:clear"));
    expect(clearCard.queryByTestId("af-card-attach-blocked")).toBeNull();

    firstRender.unmount();

    const withoutAttach = await buildSnapshot({ projectState });
    renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      { ...base, getSnapshot: async () => withoutAttach },
      { withRouter: true },
    );

    await screen.findByTestId("af-card-card:stalled");
    expect(screen.queryByTestId("af-card-attach-blocked")).toBeNull();
  });

  const renderBlocked = async (code: string, provider: string) => {
    const snapshot = await buildSnapshot({
      projectState: {
        id: PROJECT_ID,
        path: "/repos/proj-1",
        cards: [
          { key: "card:ask", origin: "card:ask", run: "run-1", card_state: "IDLE", provider },
        ],
        runs: [],
      },
      attach: {
        running: true,
        host_id: "host-1",
        reason: null,
        active_runs: [],
        blocked: [
          {
            project: PROJECT_ID,
            card: "card:ask",
            run: "run-1",
            code,
            until: null,
            count: null,
            inbox_id: null,
          },
        ],
      },
    });
    renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      { ...createMockClient(), getSnapshot: async () => snapshot },
      { withRouter: true },
    );
    return within(await screen.findByTestId("af-card-card:ask")).getByTestId(
      "af-card-attach-blocked",
    );
  };

  it.each([
    ["ko", "대화형 세션이 필요합니다.", "작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요."],
    ["en", "it needs an interactive session.", "the permission of the project or bot"],
  ] as const)(
    "says what to do when a task may not run on its own (%s)",
    async (lang, reason, next) => {
      useLocaleStore.setState({ language: lang });
      const blocked = await renderBlocked("needs_interactive_session", "claude");
      expect(blocked.textContent).toContain(reason);
      expect(within(blocked).getByTestId("af-card-attach-next").textContent).toContain(next);
    },
  );

  it.each([
    ["ko", "자동 연결을 지원하지 않는 프로바이더입니다."],
    ["en", "This provider can't be connected automatically."],
  ] as const)(
    "gives the server's reason for a provider it has never seen (%s)",
    async (lang, reason) => {
      useLocaleStore.setState({ language: lang });
      const blocked = await renderBlocked("unsupported", "never-seen");
      expect(blocked.textContent).toBe(reason);
    },
  );

  it.each([
    ["ko", "빠른 종료가 반복되어 잠시 쉬는 중입니다 · 3회 · 재시도 예정: 5분 뒤"],
    ["en", "Resting after repeated quick exits · exits: 3 · retry: in 5 min"],
  ] as const)("writes the whole reason in the screen's language (%s)", (lang, text) => {
    expect(
      formatAttachBlockedReason(
        {
          project: PROJECT_ID,
          card: "card:ask",
          run: "run-1",
          code: "backed_off",
          until: "2026-12-06T01:10:00.000Z",
          count: 3,
          inbox_id: null,
        },
        lang,
        Date.parse("2026-12-06T01:05:00.000Z"),
      ),
    ).toBe(text);
  });
});
