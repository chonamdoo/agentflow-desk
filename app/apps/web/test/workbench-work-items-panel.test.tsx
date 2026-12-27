import type { ItemOf, SessionWorkItem } from "@codeden/contracts";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isTodoListActive, TodoCard } from "@/components/thread/cards/simple-cards";
import { TooltipProvider } from "@/components/ui/tooltip";
import { formatWorkItemError, WorkItemApiError } from "@/components/workbench/work-items-api";
import { WorkItemsPanel } from "@/components/workbench/work-items-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { clearScopedComposerDraftStorage } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

async function makeHttpTestClient(
  sessions: ReturnType<typeof makeSession>[],
): Promise<CodeDenClient> {
  const base = createMockClient();
  const snap = await base.getSnapshot();
  return {
    ...base,
    kind: "http",
    getSnapshot: async () => ({ ...snap, sessions }),
  };
}

const AGENT_SESSION = makeSession({
  id: "s-c52-agent",
  projectId: "p-storefront",
  role: "agent",
  status: "idle",
  provider: "claude",
  purpose: "C52 work items",
  workKey: "task:c52",
});

const SECOND_SESSION = makeSession({
  id: "s-c52-second",
  projectId: "p-storefront",
  role: "agent",
  status: "idle",
  provider: "claude",
  purpose: "C52 session B",
  workKey: "task:c52-b",
});

const UNKNOWN_LOCAL_SESSION = makeSession({
  ...AGENT_SESSION,
  id: "s-c52-local",
  provider: "local-unknown",
  accountId: null,
  model: null,
});

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const DRAFT_SCOPE = {
  origin: "http://localhost",
  hostEnvironmentId: "env-a",
  accountScope: "account-a",
  deviceId: null,
};
const INITIAL_CONNECTION = useConnectionStore.getInitialState();

describe("WorkItemsPanel (#856 C52)", () => {
  beforeEach(() => {
    useLocaleStore.getState().setLanguage("ko");
  });

  afterEach(() => {
    vi.restoreAllMocks();
    useConnectionStore.setState(INITIAL_CONNECTION, true);
    useTranscriptsStore.setState({
      byId: {},
      lruOrder: [],
      activeSessionId: null,
      evictedCount: 0,
      subagentStopStatus: {},
    });
  });

  it("renders authority separation, creates, withdraws, and shows history", async () => {
    const itemV1 = {
      id: "wi-1",
      sessionId: AGENT_SESSION.id,
      projectId: AGENT_SESSION.projectId,
      originTurnSeq: 1,
      title: "배포 전 체크",
      assignee: "worker-c1",
      dependsOn: ["wi-0"],
      verbatimConstraint: "유료 호출 금지",
      status: "open",
      evidenceRef: null,
      revision: 1,
      createdAt: "2026-12-14T18:00:00Z",
      updatedAt: "2026-12-14T18:00:00Z",
    };
    const itemDropped = { ...itemV1, status: "dropped_by_user", revision: 2 };

    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items") && method === "POST") {
        return jsonResponse(
          {
            sessionId: AGENT_SESSION.id,
            workItem: itemV1,
            workItems: [itemV1],
            seq: 11,
            deduplicated: false,
            completionAuthority: "af_run_done_only",
            isRunDoneTruth: false,
          },
          201,
        );
      }
      if (url.endsWith("/work-items/wi-1") && method === "PATCH") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItem: itemDropped,
          workItems: [itemDropped],
          seq: 12,
          deduplicated: false,
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items/history") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          history: [
            {
              id: 2,
              sessionId: AGENT_SESSION.id,
              workItemId: "wi-1",
              revision: 2,
              action: "transitioned",
              actor: "user_host",
              fromStatus: "open",
              toStatus: "dropped_by_user",
              title: itemV1.title,
              assignee: null,
              dependsOn: [],
              verbatimConstraint: itemV1.verbatimConstraint,
              evidenceRef: null,
              idempotencyKey: null,
              createdAt: "2026-12-14T18:01:00Z",
            },
          ],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      return jsonResponse({ error: { code: "not_found", message: "unexpected" } }, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION]);

    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    const notice = await screen.findByTestId("work-items-authority-notice");
    expect(notice.textContent).toContain("run.done");
    expect(notice.textContent).toContain("TodoWrite");
    expect(notice.textContent).toContain("B2");

    fireEvent.change(screen.getByTestId("work-item-title-input"), {
      target: { value: "배포 전 체크" },
    });
    fireEvent.change(screen.getByTestId("work-item-constraint-input"), {
      target: { value: "유료 호출 금지" },
    });
    fireEvent.click(screen.getByTestId("work-item-create-btn"));

    const row = await screen.findByTestId("work-item-row-wi-1");
    expect(row.getAttribute("data-status")).toBe("open");
    expect(row.getAttribute("data-revision")).toBe("1");
    const meta = screen.getByTestId("work-item-meta-wi-1");
    expect(meta.textContent).toContain("worker-c1");
    expect(meta.textContent).toContain("wi-0");

    fireEvent.click(screen.getByTestId("work-item-drop-wi-1"));
    await waitFor(() =>
      expect(screen.getByTestId("work-item-row-wi-1").getAttribute("data-status")).toBe(
        "dropped_by_user",
      ),
    );

    fireEvent.click(screen.getByTestId("work-items-tab-history"));
    const historyRow = await screen.findByTestId("work-item-history-2");
    expect(historyRow.textContent).toContain("dropped_by_user");
    expect(fetchSpy).toHaveBeenCalled();
  });

  it("surfaces 409 stale revision conflict and 403 readonly rejection cleanly", async () => {
    const itemV1 = {
      id: "wi-stale",
      sessionId: AGENT_SESSION.id,
      projectId: AGENT_SESSION.projectId,
      originTurnSeq: 1,
      title: "충돌 항목",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "open",
      evidenceRef: null,
      revision: 1,
      createdAt: "2026-12-14T18:00:00Z",
      updatedAt: "2026-12-14T18:00:00Z",
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [itemV1],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items/wi-stale") && method === "PATCH") {
        return jsonResponse(
          { error: { code: "work_item_revision_conflict", message: "stale revision" } },
          409,
        );
      }
      if (url.endsWith("/work-items") && method === "POST") {
        return jsonResponse({ error: { code: "forbidden", message: "mobile:readonly" } }, 403);
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION]);

    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await screen.findByTestId("work-item-row-wi-stale");

    fireEvent.click(screen.getByTestId("work-item-start-wi-stale"));
    expect((await screen.findByTestId("work-items-error-code")).textContent).toBe(
      "work_item_revision_conflict",
    );

    fireEvent.change(screen.getByTestId("work-item-title-input"), {
      target: { value: "차단 시도" },
    });
    fireEvent.click(screen.getByTestId("work-item-create-btn"));
    await screen.findByTestId("work-items-readonly-banner");
    expect((screen.getByTestId("work-item-create-btn") as HTMLButtonElement).disabled).toBe(true);
  });

  it("blocks empty or whitespace evidence on verified_done and sends only user-entered evidence once", async () => {
    const item = {
      id: "wi-ev",
      sessionId: AGENT_SESSION.id,
      projectId: AGENT_SESSION.projectId,
      originTurnSeq: 1,
      title: "근거 필수 항목",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "open",
      evidenceRef: null,
      revision: 1,
      createdAt: "2026-12-14T18:00:00Z",
      updatedAt: "2026-12-14T18:00:00Z",
    };
    const patchBodies: Array<Record<string, unknown>> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [item],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items/wi-ev") && method === "PATCH") {
        const parsed = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        patchBodies.push(parsed);
        const updated = {
          ...item,
          status: "verified_done",
          evidenceRef: String(parsed.evidenceRef ?? ""),
          revision: 2,
        };
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItem: updated,
          workItems: [updated],
          seq: 20,
          deduplicated: false,
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION]);

    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await screen.findByTestId("work-item-row-wi-ev");

    const verifyBtn = screen.getByTestId("work-item-verify-wi-ev") as HTMLButtonElement;
    const evInput = screen.getByTestId("work-item-evidence-wi-ev");
    expect(verifyBtn.disabled).toBe(true);

    fireEvent.change(evInput, { target: { value: "   \t  " } });
    expect(verifyBtn.disabled).toBe(true);
    fireEvent.click(verifyBtn);
    expect(patchBodies).toHaveLength(0);

    fireEvent.change(evInput, { target: { value: "  sha256:user-proof-123  " } });
    expect(verifyBtn.disabled).toBe(false);
    fireEvent.click(verifyBtn);

    await waitFor(() =>
      expect(screen.getByTestId("work-item-row-wi-ev").getAttribute("data-status")).toBe(
        "verified_done",
      ),
    );
    expect(patchBodies).toHaveLength(1);
    expect(patchBodies[0]).toEqual({
      status: "verified_done",
      expectedRevision: 1,
      evidenceRef: "sha256:user-proof-123",
    });
  });

  it("isolates drafts, readonly errors, and delayed in-flight mutations across A -> B -> A session switches", async () => {
    let rejectDelayedA!: (err: unknown) => void;
    const delayedPromise = new Promise<Response>((_resolve, reject) => {
      rejectDelayedA = reject;
    });

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.includes(AGENT_SESSION.id) && url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.includes(SECOND_SESSION.id) && url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: SECOND_SESSION.id,
          workItems: [],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.includes(AGENT_SESSION.id) && url.endsWith("/work-items") && method === "POST") {
        return delayedPromise;
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION, SECOND_SESSION]);

    const { rerender, queryClient } = renderWithClient(
      <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />,
      client,
    );
    await screen.findByTestId("work-items-empty");

    fireEvent.change(screen.getByTestId("work-item-title-input"), {
      target: { value: "세션 A 초안" },
    });
    fireEvent.click(screen.getByTestId("work-item-create-btn"));

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <WorkItemsPanel key={SECOND_SESSION.id} sessionId={SECOND_SESSION.id} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );
    await screen.findByTestId("work-items-empty");
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe("");

    await act(async () => {
      rejectDelayedA(new Error("delayed session A failure"));
    });

    expect(screen.queryByTestId("work-items-error")).toBeNull();
    expect(screen.queryByTestId("work-items-readonly-banner")).toBeNull();
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe("");

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );
    await screen.findByTestId("work-items-empty");
    expect(screen.queryByTestId("work-items-error")).toBeNull();
  });

  it("says a stream is missing only when the provider descriptor reports false", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      jsonResponse({
        sessionId: AGENT_SESSION.id,
        workItems: [],
        completionAuthority: "af_run_done_only",
        isRunDoneTruth: false,
      }),
    );
    const base = await makeHttpTestClient([AGENT_SESSION]);
    const snap = await base.getSnapshot();
    const withFlags = (flags: { liveTodoStream?: boolean; liveSubagentStream?: boolean }) => ({
      ...base,
      getSnapshot: async () => ({
        ...snap,
        runner: {
          ...snap.runner,
          providers: snap.runner.providers.map((provider) => {
            const { liveTodoStream, liveSubagentStream, ...capabilities } = provider.capabilities;
            return { ...provider, capabilities: { ...capabilities, ...flags } };
          }),
        },
      }),
    });

    const missing = renderWithClient(
      <WorkItemsPanel sessionId={AGENT_SESSION.id} />,
      withFlags({ liveTodoStream: false, liveSubagentStream: true }),
    );
    expect((await screen.findByTestId("work-items-live-unsupported")).textContent).toBe(
      "이 AI는 할 일 목록을 실시간으로 알려 주지 않아요.",
    );
    missing.unmount();

    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, withFlags({}));
    await screen.findByTestId("work-items-empty");
    expect(screen.queryByTestId("work-items-live-unsupported")).toBeNull();
  });

  it("propagates 401 unauthorized response to connection store auth lock", async () => {
    useConnectionStore.getState().setAuth("ok");
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({ error: { code: "unauthorized", message: "revoked" } }, 401),
    );
    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await waitFor(() => expect(useConnectionStore.getState().auth).toBe("unauthorized"));
    useConnectionStore.getState().setAuth("ok");
  });

  it("preserves newer session A revision/items and session B draft when delayed session A onSuccess arrives after A -> B -> A switch", async () => {
    const baseItem: SessionWorkItem = {
      id: "wi-base",
      sessionId: AGENT_SESSION.id,
      projectId: AGENT_SESSION.projectId,
      originTurnSeq: 1,
      title: "세션 A 기준 항목",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "open",
      evidenceRef: null,
      revision: 1,
      createdAt: "2026-12-14T20:00:00Z",
      updatedAt: "2026-12-14T20:00:00Z",
    };
    const rev1Item: SessionWorkItem = {
      ...baseItem,
      id: "wi-1",
      sessionId: AGENT_SESSION.id,
      status: "open",
      revision: 1,
      evidenceRef: null,
    };
    const staleRev2Item: SessionWorkItem = {
      ...rev1Item,
      status: "in_progress",
      revision: 2,
    };
    const newerRev3Item: SessionWorkItem = {
      ...rev1Item,
      status: "verified_done",
      revision: 3,
      evidenceRef: "ci:verified-rev3",
    };
    const extraSessionAItem: SessionWorkItem = {
      ...baseItem,
      id: "wi-2",
      sessionId: AGENT_SESSION.id,
      title: "세션 A 후속 항목",
      status: "open",
      revision: 1,
      evidenceRef: null,
    };
    const sessionBItem: SessionWorkItem = {
      ...baseItem,
      id: "wi-b-1",
      sessionId: SECOND_SESSION.id,
      title: "세션 B 전용 항목",
      status: "open",
      revision: 1,
      evidenceRef: null,
    };

    let sessionAGetCount = 0;
    let resolveDelayedPatch!: (res: Response) => void;
    const delayedPatchPromise = new Promise<Response>((resolve) => {
      resolveDelayedPatch = resolve;
    });

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.includes(`/sessions/${AGENT_SESSION.id}/work-items`) && method === "GET") {
        sessionAGetCount += 1;
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: sessionAGetCount === 1 ? [rev1Item] : [newerRev3Item, extraSessionAItem],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.includes(`/sessions/${SECOND_SESSION.id}/work-items`) && method === "GET") {
        return jsonResponse({
          sessionId: SECOND_SESSION.id,
          workItems: [sessionBItem],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (
        url.includes(`/sessions/${AGENT_SESSION.id}/work-items/${rev1Item.id}`) &&
        method === "PATCH"
      ) {
        return delayedPatchPromise;
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION, SECOND_SESSION]);
    const { rerender, queryClient } = renderWithClient(
      <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />,
      client,
    );
    await screen.findByTestId("work-item-row-wi-1");

    fireEvent.click(screen.getByTestId("work-item-start-wi-1"));

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <WorkItemsPanel key={SECOND_SESSION.id} sessionId={SECOND_SESSION.id} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );
    await screen.findByTestId("work-item-row-wi-b-1");
    fireEvent.change(screen.getByTestId("work-item-title-input"), {
      target: { value: "세션 B 유지 초안" },
    });
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe(
      "세션 B 유지 초안",
    );

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId("work-item-row-wi-1").getAttribute("data-revision")).toBe("3");
      expect(screen.getByTestId("work-item-row-wi-1").getAttribute("data-status")).toBe(
        "verified_done",
      );
      expect(screen.getByTestId("work-item-row-wi-2")).toBeTruthy();
    });
    const getCountBeforeStale = sessionAGetCount;

    await act(async () => {
      resolveDelayedPatch(
        jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItem: staleRev2Item,
          workItems: [staleRev2Item],
          seq: 20,
          deduplicated: false,
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        }),
      );
    });

    await waitFor(() => {
      expect(sessionAGetCount).toBeGreaterThan(getCountBeforeStale);
    });
    expect(screen.getByTestId("work-item-row-wi-1").getAttribute("data-revision")).toBe("3");
    expect(screen.getByTestId("work-item-row-wi-1").getAttribute("data-status")).toBe(
      "verified_done",
    );
    expect(screen.getByTestId("work-item-row-wi-2")).toBeTruthy();

    const cachedB = queryClient.getQueryData<{ workItems: SessionWorkItem[] }>([
      "session-work-items",
      SECOND_SESSION.id,
    ]);
    expect(cachedB?.workItems.map((item) => item.id)).toEqual(["wi-b-1"]);
  });

  it("reuses idempotencyKey on retry for identical draft, rotates on change or success, and blocks offline duplicate creates", async () => {
    const postBodies: Array<Record<string, unknown>> = [];
    let rejectFirst!: (err: unknown) => void;
    let postAttempt = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items") && method === "POST") {
        postAttempt += 1;
        const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        postBodies.push(body);
        if (postAttempt === 1) {
          return new Promise<Response>((_resolve, reject) => {
            rejectFirst = reject;
          });
        }
        if (postAttempt === 2) {
          throw new TypeError("network down");
        }
        const created: SessionWorkItem = {
          id: `wi-idem-${postAttempt}`,
          sessionId: AGENT_SESSION.id,
          projectId: AGENT_SESSION.projectId,
          originTurnSeq: postAttempt,
          title: String(body.title ?? ""),
          assignee: null,
          dependsOn: [],
          verbatimConstraint:
            typeof body.verbatimConstraint === "string" ? body.verbatimConstraint : null,
          status: "open",
          evidenceRef: null,
          revision: 1,
          createdAt: "2026-12-25T07:00:00Z",
          updatedAt: "2026-12-25T07:00:00Z",
        };
        return jsonResponse(
          {
            sessionId: AGENT_SESSION.id,
            workItem: created,
            workItems: [created],
            seq: 30 + postAttempt,
            deduplicated: false,
            completionAuthority: "af_run_done_only",
            isRunDoneTruth: false,
          },
          201,
        );
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await screen.findByTestId("work-items-empty");

    const titleInput = screen.getByTestId("work-item-title-input") as HTMLInputElement;
    const constraintInput = screen.getByTestId("work-item-constraint-input") as HTMLInputElement;
    const createBtn = screen.getByTestId("work-item-create-btn");

    fireEvent.change(titleInput, { target: { value: "중복 방지 할 일" } });
    fireEvent.change(constraintInput, { target: { value: "원본 제약" } });
    fireEvent.click(createBtn);
    fireEvent.click(createBtn);
    await waitFor(() => expect(postBodies).toHaveLength(1));
    const firstKey = postBodies[0]?.idempotencyKey;
    expect(typeof firstKey).toBe("string");
    expect(String(firstKey).length).toBeGreaterThan(0);

    await act(async () => {
      rejectFirst(new TypeError("connection dropped"));
    });
    await screen.findByTestId("work-items-error");
    expect(titleInput.value).toBe("중복 방지 할 일");
    expect(constraintInput.value).toBe("원본 제약");

    act(() => {
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    fireEvent.click(createBtn);
    await waitFor(() =>
      expect(screen.getByTestId("work-items-error-code").textContent).toBe("offline"),
    );
    expect(postBodies).toHaveLength(1);
    expect(titleInput.value).toBe("중복 방지 할 일");

    act(() => {
      useConnectionStore.getState().markHealthy(Date.now());
    });
    await waitFor(() => expect((createBtn as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(createBtn);
    await waitFor(() => expect(postBodies).toHaveLength(2));
    expect(postBodies[1]?.idempotencyKey).toBe(firstKey);
    await waitFor(() => expect((createBtn as HTMLButtonElement).disabled).toBe(false));

    fireEvent.change(constraintInput, { target: { value: "바뀐 제약" } });
    fireEvent.click(createBtn);
    await waitFor(() => expect(postBodies).toHaveLength(3));
    const thirdKey = postBodies[2]?.idempotencyKey;
    expect(typeof thirdKey).toBe("string");
    expect(thirdKey).not.toBe(firstKey);
    await waitFor(() => expect(titleInput.value).toBe(""));

    fireEvent.change(titleInput, { target: { value: "중복 방지 할 일" } });
    fireEvent.change(constraintInput, { target: { value: "바뀐 제약" } });
    fireEvent.click(createBtn);
    await waitFor(() => expect(postBodies).toHaveLength(4));
    expect(postBodies[3]?.idempotencyKey).not.toBe(thirdKey);
  });

  it("renders distinct localized messages for each 409 conflict code and refreshes the list", async () => {
    const item: SessionWorkItem = {
      id: "wi-409",
      sessionId: AGENT_SESSION.id,
      projectId: AGENT_SESSION.projectId,
      originTurnSeq: 1,
      title: "충돌 구분 할 일",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "open",
      evidenceRef: null,
      revision: 1,
      createdAt: "2026-12-25T07:00:00Z",
      updatedAt: "2026-12-25T07:00:00Z",
    };
    const codes = [
      "work_item_revision_conflict",
      "work_item_unmet_dependencies",
      "work_item_terminal_revival_blocked",
      "work_item_idempotency_conflict",
    ] as const;
    let currentCode: string = codes[0];
    let getCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        getCount += 1;
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [item],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items/wi-409") && method === "PATCH") {
        return jsonResponse(
          { error: { code: currentCode, message: `conflict: ${currentCode}` } },
          409,
        );
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await screen.findByTestId("work-item-row-wi-409");

    const koMessages: string[] = [];
    for (const code of codes) {
      currentCode = code;
      const beforeGets = getCount;
      fireEvent.click(screen.getByTestId("work-item-start-wi-409"));
      await waitFor(() =>
        expect(screen.getByTestId("work-items-error-code").textContent).toBe(code),
      );
      await waitFor(() => expect(getCount).toBeGreaterThan(beforeGets));
      await waitFor(() =>
        expect((screen.getByTestId("work-item-start-wi-409") as HTMLButtonElement).disabled).toBe(
          false,
        ),
      );
      koMessages.push(screen.getByTestId("work-items-error").querySelector("p")?.textContent ?? "");
    }
    expect(new Set(koMessages).size).toBe(codes.length);

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
    const enMessages: string[] = [];
    for (const code of codes) {
      currentCode = code;
      fireEvent.click(screen.getByTestId("work-item-start-wi-409"));
      await waitFor(() =>
        expect(screen.getByTestId("work-items-error-code").textContent).toBe(code),
      );
      await waitFor(() =>
        expect((screen.getByTestId("work-item-start-wi-409") as HTMLButtonElement).disabled).toBe(
          false,
        ),
      );
      const msg = screen.getByTestId("work-items-error").querySelector("p")?.textContent ?? "";
      expect(msg).not.toMatch(/[가-힣]/);
      enMessages.push(msg);
    }
    expect(new Set(enMessages).size).toBe(codes.length);
  });

  it.each([AGENT_SESSION, UNKNOWN_LOCAL_SESSION])(
    "reopens finished and dropped items with allowReopen and hides reopen when readonly or archived ($provider)",
    async (session) => {
      const doneItem: SessionWorkItem = {
        id: "wi-done",
        sessionId: session.id,
        projectId: session.projectId,
        originTurnSeq: 1,
        title: "끝난 할 일",
        assignee: null,
        dependsOn: [],
        verbatimConstraint: null,
        status: "verified_done",
        evidenceRef: "ci:ok",
        revision: 2,
        createdAt: "2026-12-25T07:00:00Z",
        updatedAt: "2026-12-25T07:01:00Z",
      };
      const droppedItem: SessionWorkItem = {
        ...doneItem,
        id: "wi-drop",
        title: "뺀 할 일",
        status: "dropped_by_user",
        evidenceRef: null,
        revision: 3,
      };
      let serverItems: SessionWorkItem[] = [doneItem, droppedItem];
      const patchBodies: Array<{ url: string; body: Record<string, unknown> }> = [];

      vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
        const url = typeof input === "string" ? input : input.toString();
        const method = init?.method ?? "GET";
        if (url.endsWith("/work-items") && method === "GET") {
          return jsonResponse({
            sessionId: session.id,
            workItems: serverItems,
            completionAuthority: "af_run_done_only",
            isRunDoneTruth: false,
          });
        }
        if (method === "PATCH") {
          const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
          patchBodies.push({ url, body });
          const targetId = url.split("/").at(-1) ?? "";
          const target = serverItems.find((entry) => entry.id === targetId);
          if (!target) return jsonResponse({}, 404);
          const updated: SessionWorkItem = {
            ...target,
            status: "open",
            revision: target.revision + 1,
          };
          serverItems = serverItems.map((entry) => (entry.id === targetId ? updated : entry));
          return jsonResponse({
            sessionId: session.id,
            workItem: updated,
            workItems: serverItems,
            seq: 40 + patchBodies.length,
            deduplicated: false,
            completionAuthority: "af_run_done_only",
            isRunDoneTruth: false,
          });
        }
        return jsonResponse({}, 404);
      });

      const client = await makeHttpTestClient([session]);
      const { unmount } = renderWithClient(<WorkItemsPanel sessionId={session.id} />, client);
      await screen.findByTestId("work-item-reopen-wi-done");
      expect(screen.queryByTestId("work-items-ai-todos")).toBeNull();

      fireEvent.click(screen.getByTestId("work-item-reopen-wi-done"));
      await waitFor(() =>
        expect(screen.getByTestId("work-item-row-wi-done").getAttribute("data-status")).toBe(
          "open",
        ),
      );
      await waitFor(() =>
        expect((screen.getByTestId("work-item-reopen-wi-drop") as HTMLButtonElement).disabled).toBe(
          false,
        ),
      );
      fireEvent.click(screen.getByTestId("work-item-reopen-wi-drop"));
      await waitFor(() =>
        expect(screen.getByTestId("work-item-row-wi-drop").getAttribute("data-status")).toBe(
          "open",
        ),
      );
      expect(patchBodies).toHaveLength(2);
      expect(patchBodies[0]?.body).toEqual({
        status: "open",
        expectedRevision: 2,
        allowReopen: true,
      });
      expect(patchBodies[1]?.body).toEqual({
        status: "open",
        expectedRevision: 3,
        allowReopen: true,
      });
      unmount();

      serverItems = [doneItem, droppedItem];
      act(() => {
        useConnectionStore.setState({ viewOnly: true });
      });
      const viewOnlyRender = renderWithClient(<WorkItemsPanel sessionId={session.id} />, client);
      await screen.findByTestId("work-item-row-wi-done");
      expect(screen.queryByTestId("work-item-reopen-wi-done")).toBeNull();
      expect(screen.queryByTestId("work-item-reopen-wi-drop")).toBeNull();
      viewOnlyRender.unmount();

      act(() => {
        useConnectionStore.setState({ viewOnly: false });
      });
      const archivedSession = makeSession({
        ...session,
        archivedAt: "2026-12-25T07:05:00Z",
      });
      const archivedClient = await makeHttpTestClient([archivedSession]);
      renderWithClient(<WorkItemsPanel sessionId={archivedSession.id} />, archivedClient);
      await screen.findByTestId("work-item-row-wi-done");
      expect(screen.getByTestId("work-items-readonly-banner")).toBeTruthy();
      expect(screen.queryByTestId("work-item-reopen-wi-done")).toBeNull();
      expect(screen.queryByTestId("work-item-reopen-wi-drop")).toBeNull();
    },
  );

  it.each([AGENT_SESSION, UNKNOWN_LOCAL_SESSION])(
    "shows latest root AI todo_list read-only without extra fetch, ignores subagent lists, and updates live ($provider)",
    async (session) => {
      const requestedUrls: string[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
        const url = typeof input === "string" ? input : input.toString();
        requestedUrls.push(url);
        if (url.endsWith("/work-items")) {
          return jsonResponse({
            sessionId: session.id,
            workItems: [],
            completionAuthority: "af_run_done_only",
            isRunDoneTruth: false,
          });
        }
        return jsonResponse({}, 404);
      });

      const now = "2026-12-25T07:00:00Z";
      const rootTodo: ItemOf<"todo_list"> = {
        id: "todo-root-1",
        kind: "todo_list",
        status: "in_progress",
        todos: [
          { id: "r1", text: "루트 할 일 첫째", status: "completed" },
          { id: "r2", text: "루트 할 일 둘째", status: "pending" },
        ],
      };
      const childTodo: ItemOf<"todo_list"> = {
        id: "todo-child-1",
        kind: "todo_list",
        status: "in_progress",
        todos: [{ id: "c1", text: "하위 작업 할 일", status: "pending" }],
      };

      useTranscriptsStore.getState().load(
        {
          session: { ...session, rootThreadId: "th-root" },
          seq: 1,
          threads: [
            {
              id: "th-root",
              sessionId: session.id,
              parentThreadId: null,
              parentItemId: null,
              title: null,
              agentType: null,
              createdAt: now,
            },
            {
              id: "th-child",
              sessionId: session.id,
              parentThreadId: "th-root",
              parentItemId: "sub-1",
              title: "sub",
              agentType: "worker",
              createdAt: now,
            },
          ],
          turns: [
            {
              id: "turn-root-1",
              threadId: "th-root",
              sessionId: session.id,
              status: "running",
              startedAt: now,
              completedAt: null,
              error: null,
            },
            {
              id: "turn-child-1",
              threadId: "th-child",
              sessionId: session.id,
              status: "running",
              startedAt: now,
              completedAt: null,
              error: null,
            },
          ],
          items: [
            {
              sessionId: session.id,
              threadId: "th-root",
              turnId: "turn-root-1",
              position: 0,
              item: rootTodo,
              createdAt: now,
              updatedAt: now,
            },
            {
              sessionId: session.id,
              threadId: "th-child",
              turnId: "turn-child-1",
              position: 0,
              item: childTodo,
              createdAt: now,
              updatedAt: now,
            },
          ],
          earlierTurns: 0,
        },
        { replace: true },
      );

      const client = await makeHttpTestClient([session]);
      renderWithClient(<WorkItemsPanel sessionId={session.id} />, client);
      const aiCard = await screen.findByTestId("work-items-ai-todos");
      expect(aiCard.textContent).toContain("AI가 적은 할 일 1/2");
      expect(aiCard.textContent).toContain("루트 할 일 첫째");
      expect(aiCard.textContent).not.toContain("하위 작업 할 일");
      expect(screen.getByText("내 할 일")).toBeTruthy();
      expect(requestedUrls.some((url) => url.includes("/snapshot"))).toBe(false);

      act(() => {
        useTranscriptsStore.getState().apply(
          session.id,
          {
            type: "item.updated",
            threadId: "th-root",
            turnId: "turn-root-1",
            item: {
              ...rootTodo,
              todos: [
                { id: "r1", text: "루트 할 일 첫째", status: "completed" },
                { id: "r2", text: "루트 할 일 둘째", status: "completed" },
              ],
            },
          },
          2,
          now,
        );
      });
      expect(screen.getByTestId("work-items-ai-todos").textContent).toContain(
        "AI가 적은 할 일 2/2",
      );

      act(() => {
        useTranscriptsStore.getState().apply(
          session.id,
          {
            type: "item.updated",
            threadId: "th-root",
            turnId: "turn-root-1",
            item: { ...rootTodo, status: "completed", todos: [] },
          },
          3,
          now,
        );
      });
      expect(screen.queryByTestId("work-items-ai-todos")).toBeNull();
    },
  );

  it("spins in_progress todo rows only while their owning turn is running", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({
        sessionId: AGENT_SESSION.id,
        workItems: [],
        completionAuthority: "af_run_done_only",
        isRunDoneTruth: false,
      }),
    );

    const now = "2026-12-25T07:00:00Z";
    const todoItem: ItemOf<"todo_list"> = {
      id: "todo-spin-1",
      kind: "todo_list",
      status: "in_progress",
      todos: [{ id: "s1", text: "진행 중 표시 확인", status: "in_progress" }],
    };

    useTranscriptsStore.getState().load(
      {
        session: { ...AGENT_SESSION, rootThreadId: "th-root" },
        seq: 1,
        threads: [
          {
            id: "th-root",
            sessionId: AGENT_SESSION.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: now,
          },
        ],
        turns: [
          {
            id: "turn-spin-1",
            threadId: "th-root",
            sessionId: AGENT_SESSION.id,
            status: "running",
            startedAt: now,
            completedAt: null,
            error: null,
          },
        ],
        items: [
          {
            sessionId: AGENT_SESSION.id,
            threadId: "th-root",
            turnId: "turn-spin-1",
            position: 0,
            item: todoItem,
            createdAt: now,
            updatedAt: now,
          },
        ],
        earlierTurns: 0,
      },
      { replace: true },
    );

    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    const aiCard = await screen.findByTestId("work-items-ai-todos");
    expect(aiCard.querySelector('[data-todo-icon="running"]')?.getAttribute("class")).toContain(
      "animate-spin",
    );

    const runningCard = render(
      <TodoCard
        item={todoItem}
        active={isTodoListActive(todoItem, useTranscriptsStore.getState().byId[AGENT_SESSION.id])}
      />,
    );
    expect(
      runningCard.container.querySelector('[data-todo-icon="running"]')?.getAttribute("class"),
    ).toContain("animate-spin");

    act(() => {
      useTranscriptsStore.getState().apply(
        AGENT_SESSION.id,
        {
          type: "turn.completed",
          threadId: "th-root",
          turnId: "turn-spin-1",
        },
        2,
        now,
      );
    });
    expect(
      screen.getByTestId("work-items-ai-todos").querySelector('[data-todo-icon="running"]'),
    ).toBeNull();
    const panelStopped = screen
      .getByTestId("work-items-ai-todos")
      .querySelector('[data-todo-icon="stopped"]');
    expect(panelStopped).not.toBeNull();
    expect(panelStopped?.getAttribute("class") ?? "").not.toContain("animate-spin");

    runningCard.rerender(
      <TodoCard
        item={todoItem}
        active={isTodoListActive(todoItem, useTranscriptsStore.getState().byId[AGENT_SESSION.id])}
      />,
    );
    expect(runningCard.container.querySelector('[data-todo-icon="running"]')).toBeNull();
    const cardStopped = runningCard.container.querySelector('[data-todo-icon="stopped"]');
    expect(cardStopped).not.toBeNull();
    expect(cardStopped?.getAttribute("class") ?? "").not.toContain("animate-spin");
  });

  it("keeps drafts in memory per session across remounts without localStorage and clears them only on save success", async () => {
    window.localStorage.clear();
    clearScopedComposerDraftStorage();
    let shouldFail = true;
    const createKeys: unknown[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        const sessionId = url.includes(SECOND_SESSION.id) ? SECOND_SESSION.id : AGENT_SESSION.id;
        return jsonResponse({
          sessionId,
          workItems: [],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items") && method === "POST") {
        createKeys.push(JSON.parse(String(init?.body ?? "{}")).idempotencyKey);
        if (shouldFail) {
          return jsonResponse({ error: { code: "server_error", message: "save failed" } }, 500);
        }
        const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        const created: SessionWorkItem = {
          id: "wi-draft-saved",
          sessionId: AGENT_SESSION.id,
          projectId: AGENT_SESSION.projectId,
          originTurnSeq: 1,
          title: String(body.title ?? ""),
          assignee: null,
          dependsOn: [],
          verbatimConstraint:
            typeof body.verbatimConstraint === "string" ? body.verbatimConstraint : null,
          status: "open",
          evidenceRef: null,
          revision: 1,
          createdAt: "2026-12-25T12:00:00Z",
          updatedAt: "2026-12-25T12:00:00Z",
        };
        return jsonResponse(
          {
            sessionId: AGENT_SESSION.id,
            workItem: created,
            workItems: [created],
            seq: 51,
            deduplicated: false,
            completionAuthority: "af_run_done_only",
            isRunDoneTruth: false,
          },
          201,
        );
      }
      return jsonResponse({}, 404);
    });

    const client = await makeHttpTestClient([AGENT_SESSION, SECOND_SESSION]);
    const first = renderWithClient(
      <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />,
      client,
    );
    await screen.findByTestId("work-items-empty");
    fireEvent.change(screen.getByTestId("work-item-title-input"), {
      target: { value: "폭 경계 초안" },
    });
    fireEvent.change(screen.getByTestId("work-item-constraint-input"), {
      target: { value: "제약 유지" },
    });
    first.unmount();

    const stored = Array.from(
      { length: window.localStorage.length },
      (_, i) => window.localStorage.getItem(window.localStorage.key(i) ?? "") ?? "",
    ).join("");
    expect(stored).not.toContain("폭 경계 초안");
    expect(stored).not.toContain("제약 유지");

    const second = renderWithClient(
      <WorkItemsPanel key={SECOND_SESSION.id} sessionId={SECOND_SESSION.id} />,
      client,
    );
    await screen.findByTestId("work-items-empty");
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe("");
    expect((screen.getByTestId("work-item-constraint-input") as HTMLInputElement).value).toBe("");
    second.unmount();

    const failed = renderWithClient(
      <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />,
      client,
    );
    await screen.findByTestId("work-items-empty");
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe(
      "폭 경계 초안",
    );
    expect((screen.getByTestId("work-item-constraint-input") as HTMLInputElement).value).toBe(
      "제약 유지",
    );

    fireEvent.click(screen.getByTestId("work-item-create-btn"));
    await screen.findByTestId("work-items-error");
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe(
      "폭 경계 초안",
    );
    expect((screen.getByTestId("work-item-constraint-input") as HTMLInputElement).value).toBe(
      "제약 유지",
    );

    failed.unmount();
    renderWithClient(
      <WorkItemsPanel key={AGENT_SESSION.id} sessionId={AGENT_SESSION.id} />,
      client,
    );
    await screen.findByTestId("work-items-empty");
    shouldFail = false;
    fireEvent.click(screen.getByTestId("work-item-create-btn"));
    await screen.findByTestId("work-item-row-wi-draft-saved");
    expect(createKeys).toHaveLength(2);
    expect(createKeys[0]).toBeTruthy();
    expect(createKeys[1]).toBe(createKeys[0]);
    expect((screen.getByTestId("work-item-title-input") as HTMLInputElement).value).toBe("");
    expect((screen.getByTestId("work-item-constraint-input") as HTMLInputElement).value).toBe("");
  });

  it.each([
    ["the sign-in is refused", () => useConnectionStore.getState().setAuth("unauthorized")],
    ["the account changes", () => useConnectionStore.getState().setAccountScope("account-b")],
    [
      "the computer changes",
      () =>
        useConnectionStore.setState({
          hostInstanceId: "host-b",
          draftScope: { ...DRAFT_SCOPE, hostEnvironmentId: "env-b" },
        }),
    ],
  ])("drops the draft when %s", async (_name, change) => {
    act(() => {
      useConnectionStore.setState({
        auth: "ok",
        accountScope: "account-a",
        hostInstanceId: "host-a",
        draftScope: DRAFT_SCOPE,
        checkingDrafts: false,
      });
    });
    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    const title = (await screen.findByTestId("work-item-title-input")) as HTMLInputElement;
    const constraint = screen.getByTestId("work-item-constraint-input") as HTMLInputElement;
    fireEvent.change(title, { target: { value: "앞사람의 할 일" } });
    fireEvent.change(constraint, { target: { value: "앞사람의 조건" } });
    expect(title.value).toBe("앞사람의 할 일");

    act(() => useConnectionStore.setState({ hostInstanceId: "host-a-restarted" }));
    expect(title.value).toBe("앞사람의 할 일");
    expect(constraint.value).toBe("앞사람의 조건");

    act(change);

    expect(title.value).toBe("");
    expect(constraint.value).toBe("");
  });

  it("distinguishes unemitted AI plan (null) from explicit clear (entries: []) and preserves inner step status when outer turn closes", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({
        sessionId: AGENT_SESSION.id,
        workItems: [],
        completionAuthority: "af_run_done_only",
        isRunDoneTruth: false,
      }),
    );

    const now = "2026-12-26T12:00:00Z";
    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await screen.findByTestId("work-items-empty");

    expect(screen.queryByTestId("work-items-ai-todos")).toBeNull();
    expect(screen.queryByTestId("work-items-ai-todos-cleared")).toBeNull();

    const activePlan: ItemOf<"todo_list"> = {
      id: "todo-life-1",
      kind: "todo_list",
      status: "in_progress",
      todos: [
        { id: "step-1", text: "완료된 단계", status: "completed" },
        { id: "step-2", text: "진행 중이던 단계", status: "in_progress" },
      ],
    };

    act(() => {
      useTranscriptsStore.getState().load(
        {
          session: { ...AGENT_SESSION, rootThreadId: "th-root" },
          seq: 1,
          threads: [
            {
              id: "th-root",
              sessionId: AGENT_SESSION.id,
              parentThreadId: null,
              parentItemId: null,
              title: null,
              agentType: null,
              createdAt: now,
            },
          ],
          turns: [
            {
              id: "turn-1",
              threadId: "th-root",
              sessionId: AGENT_SESSION.id,
              status: "running",
              startedAt: now,
              completedAt: null,
              error: null,
            },
          ],
          items: [
            {
              sessionId: AGENT_SESSION.id,
              threadId: "th-root",
              turnId: "turn-1",
              position: 0,
              item: activePlan,
              createdAt: now,
              updatedAt: now,
            },
          ],
          earlierTurns: 0,
        },
        { replace: true },
      );
    });

    const activeCard = await screen.findByTestId("work-items-ai-todos");
    expect(activeCard.querySelector('[data-todo-icon="running"]')).not.toBeNull();
    expect(screen.queryByTestId("work-items-ai-todos-cleared")).toBeNull();

    act(() => {
      useTranscriptsStore.getState().apply(
        AGENT_SESSION.id,
        {
          type: "turn.completed",
          threadId: "th-root",
          turnId: "turn-1",
        },
        2,
        now,
      );
    });

    const closedTurnCard = screen.getByTestId("work-items-ai-todos");
    expect(closedTurnCard.querySelector('[data-todo-icon="running"]')).toBeNull();
    expect(closedTurnCard.querySelector('[data-todo-icon="stopped"]')).not.toBeNull();
    expect(closedTurnCard.textContent).toContain("1/2");

    act(() => {
      useTranscriptsStore.getState().apply(
        AGENT_SESSION.id,
        {
          type: "item.updated",
          threadId: "th-root",
          turnId: "turn-1",
          item: { ...activePlan, status: "completed", todos: [] },
        },
        3,
        now,
      );
    });

    expect(screen.queryByTestId("work-items-ai-todos")).toBeNull();
    expect(screen.getByTestId("work-items-ai-todos-cleared").getAttribute("data-plan-state")).toBe(
      "cleared",
    );
  });

  it("displays pinned, humanProtected, and lastEditor badges, sends expectedRevision, and formats all 6 D23 conflict codes", async () => {
    const protectedItem = {
      id: "wi-prot-1",
      sessionId: AGENT_SESSION.id,
      projectId: AGENT_SESSION.projectId,
      originTurnSeq: 1,
      title: "사람이 보호한 항목",
      assignee: null,
      dependsOn: [],
      verbatimConstraint: null,
      status: "open" as const,
      evidenceRef: null,
      revision: 4,
      pinned: true,
      humanProtected: true,
      lastEditor: "human" as const,
      createdAt: "2026-12-26T12:00:00Z",
      updatedAt: "2026-12-26T12:00:00Z",
    };
    const patchBodies: Array<Record<string, unknown>> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.endsWith("/work-items") && method === "GET") {
        return jsonResponse({
          sessionId: AGENT_SESSION.id,
          workItems: [protectedItem],
          completionAuthority: "af_run_done_only",
          isRunDoneTruth: false,
        });
      }
      if (url.endsWith("/work-items/wi-prot-1") && method === "PATCH") {
        patchBodies.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>);
        return jsonResponse(
          { error: { code: "work_item_human_protected", message: "protected" } },
          409,
        );
      }
      return jsonResponse({
        sessionId: AGENT_SESSION.id,
        history: [],
        isRunDoneTruth: false,
        completionAuthority: "af_run_done_only",
      });
    });

    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);

    const row = await screen.findByTestId("work-item-row-wi-prot-1");
    expect(row.getAttribute("data-pinned")).toBe("true");
    expect(row.getAttribute("data-human-protected")).toBe("true");
    expect(row.getAttribute("data-last-editor")).toBe("human");
    expect(screen.getByTestId("work-item-pinned-wi-prot-1").textContent).toBe("고정");
    expect(screen.getByTestId("work-item-protected-wi-prot-1").textContent).toBe("사람 보호");
    expect(screen.getByTestId("work-item-last-editor-wi-prot-1").textContent).toBe(
      "마지막 수정: 사람",
    );

    fireEvent.click(screen.getByTestId("work-item-start-wi-prot-1"));
    await waitFor(() => {
      expect(screen.getByTestId("work-items-error-code").textContent).toBe(
        "work_item_human_protected",
      );
    });
    expect(patchBodies[0]?.expectedRevision).toBe(4);

    for (const [status, code] of [
      [409, "work_item_revision_conflict"],
      [409, "work_item_human_protected"],
      [409, "work_item_terminal_locked"],
      [409, "work_item_idempotency_mismatch"],
      [409, "work_item_idempotency_conflict"],
      [409, "work_item_dependency_incomplete"],
      [400, "too_many_work_items"],
      [400, "work_item_limit_exceeded"],
    ] as const) {
      const formatted = formatWorkItemError(new WorkItemApiError(status, code, "conflict"), true);
      expect(formatted.code).toBe(code);
      expect(formatted.message).toContain(code);
      expect(formatted.message).not.toContain("지금 상태에서는 바꿀 수 없어요.");
      if (status === 400) {
        expect(formatted.message).toContain("최대 개수");
      }
    }
  });

  it("does not show cleared AI plan notice when an empty todo_list is failed or in_progress", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({
        sessionId: AGENT_SESSION.id,
        workItems: [],
        completionAuthority: "af_run_done_only",
        isRunDoneTruth: false,
      }),
    );

    const now = "2026-12-26T12:00:00Z";
    const client = await makeHttpTestClient([AGENT_SESSION]);
    renderWithClient(<WorkItemsPanel sessionId={AGENT_SESSION.id} />, client);
    await screen.findByTestId("work-items-empty");

    for (const status of ["in_progress", "failed", "declined"] as const) {
      act(() => {
        useTranscriptsStore.getState().load(
          {
            session: { ...AGENT_SESSION, rootThreadId: "th-root" },
            seq: 1,
            threads: [
              {
                id: "th-root",
                sessionId: AGENT_SESSION.id,
                parentThreadId: null,
                parentItemId: null,
                title: null,
                agentType: null,
                createdAt: now,
              },
            ],
            turns: [
              {
                id: "turn-1",
                threadId: "th-root",
                sessionId: AGENT_SESSION.id,
                status: "running",
                startedAt: now,
                completedAt: null,
                error: null,
              },
            ],
            items: [
              {
                sessionId: AGENT_SESSION.id,
                threadId: "th-root",
                turnId: "turn-1",
                position: 0,
                item: {
                  id: `todo-empty-${status}`,
                  kind: "todo_list",
                  status,
                  todos: [],
                },
                createdAt: now,
                updatedAt: now,
              },
            ],
            earlierTurns: 0,
          },
          { replace: true },
        );
      });
      expect(screen.queryByTestId("work-items-ai-todos-cleared")).toBeNull();
      expect(screen.queryByTestId("work-items-ai-todos")).toBeNull();
    }
  });
});
