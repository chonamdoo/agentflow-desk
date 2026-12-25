import {
  type AfAttachState,
  type AfProjectState,
  InboxItem,
  type Snapshot,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { extractAttachRetryTarget } from "@/components/af/af-attach";
import { InboxActions } from "@/components/inbox/inbox-actions";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { RunFailedActions } from "@/components/inbox/run-failed-actions";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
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
