import type { SessionWorkItem } from "@codeden/contracts";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { WorkItemsPanel } from "@/components/workbench/work-items-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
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

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

describe("WorkItemsPanel (#856 C52)", () => {
  beforeEach(() => {
    useLocaleStore.getState().setLanguage("ko");
  });

  afterEach(() => {
    vi.restoreAllMocks();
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
});
