import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WorkItemsPanel } from "@/components/workbench/work-items-panel";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const AGENT_SESSION = makeSession({
  id: "s-c52-agent",
  projectId: "p-storefront",
  role: "agent",
  status: "idle",
  provider: "claude",
  purpose: "C52 work items",
  workKey: "task:c52",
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
      assignee: null,
      dependsOn: [],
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

    const client = createMockClient();
    const snap = await client.getSnapshot();
    client.getSnapshot = async () => ({ ...snap, sessions: [AGENT_SESSION] });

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

    const client = createMockClient();
    const snap = await client.getSnapshot();
    client.getSnapshot = async () => ({ ...snap, sessions: [AGENT_SESSION] });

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
});
