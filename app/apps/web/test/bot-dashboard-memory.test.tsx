import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotDashboardPanel } from "@/components/bots/bot-dashboard-panel";
import { BotMemoryPanel, syncRemoteBotMemory } from "@/components/bots/bot-memory-panel";
import type { BotDashboardDecision } from "@/components/bots/dashboard-memory-schemas";
import { createMockClient } from "@/lib/api/mock";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResp(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeEmptyDashboard(botId = "bot-1") {
  return {
    botId,
    state: "empty" as const,
    goal: "",
    milestones: [],
    preview: null,
    confirmed: null,
    confirmedVersion: 0,
    metrics: [],
    decisionItems: [],
    pendingApprovalsCount: 0,
    staleAfterSec: 3600,
    lastDataUpdatedAt: null,
    freshness: "unknown" as const,
    stale: false,
    starterQuestions: [
      {
        questionId: "q-1",
        label: "Daily summary",
        prompt: "Summarize today's progress",
        autoSend: false as const,
      },
    ],
    codingComplete: false as const,
    completionTruth: "bot_milestone" as const,
  };
}

function makeNote(overrides: Partial<Record<string, unknown>> = {}) {
  return {
    botId: "bot-1",
    noteId: "note-1",
    rev: 1,
    title: "Release checklist",
    body: "Verify migrations before deploy",
    bodySha256: "a".repeat(64),
    provenance: "owner",
    status: "active",
    sourceRunId: null,
    sourceTaint: 0,
    sourceRef: null,
    scopeRef: null,
    pinned: true,
    priority: 1,
    expiresAt: null,
    createdAt: 1700000000000,
    updatedAt: 1700000000000,
    expiryNoticeEmitted: false,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  useLocaleStore.setState({ language: "en" });
  useConnectionStore.getState().resetHostConnection();
});

describe("BotDashboardPanel and dashboard API", () => {
  it("adds a decision to the latest saved list and stops at the server limit", async () => {
    const saved = (count: number) =>
      Array.from({ length: count }, (_, index) => ({
        itemId: `saved-${index}`,
        title: `Saved ${index}`,
        reason: "Agreed in review",
        status: "resolved",
        evidenceLinks: [
          { kind: "work_item", targetId: `wi-${index}`, label: "Schedule", verified: true },
        ],
        updatedAt: 1700000000000,
      }));
    let decisionItems = saved(1);
    const sent: Array<{ decisionItems: Array<Record<string, unknown>> }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://localhost");
      if (init?.method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/decisions") {
        const body = JSON.parse(String(init.body));
        sent.push(body);
        decisionItems = body.decisionItems.map((item: object) => ({
          reason: "",
          evidenceLinks: [],
          ...item,
          updatedAt: 1700000001000,
        }));
        return jsonResp({ botId: "bot-1", decisionItems });
      }
      return jsonResp({ ...makeEmptyDashboard("bot-1"), decisionItems });
    });
    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-dashboard-decision-saved-0");

    decisionItems = saved(63);
    const title = screen.getByTestId("bot-dashboard-decision-title-input");
    fireEvent.change(title, { target: { value: "Send a reminder first" } });
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-submit-btn"));
    await screen.findByText("Send a reminder first");
    expect(sent).toHaveLength(1);
    expect(sent[0]?.decisionItems).toHaveLength(64);
    const { updatedAt: _updatedAt, ...first } = saved(1)[0] ?? {};
    expect(sent[0]?.decisionItems[0]).toEqual(first);

    fireEvent.change(title, { target: { value: "One too many" } });
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-submit-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain("64"),
    );
    expect(sent).toHaveLength(1);
    expect((title as HTMLInputElement).value).toBe("One too many");
  });

  it("confirms an open decision using the latest list, preserves concurrent items and evidenceLinks, sends decisionsVersion, renders Korean labels, and ignores double clicks", async () => {
    useLocaleStore.setState({ language: "ko" });
    const deadlineEvidence: BotDashboardDecision["evidenceLinks"] = [
      { kind: "work_item", targetId: "wi-1", label: "Schedule", verified: true },
    ];
    const initialItems: BotDashboardDecision[] = [
      {
        itemId: "dec-done",
        title: "Close applications",
        reason: "Review takes ten days",
        status: "resolved",
        evidenceLinks: deadlineEvidence,
        updatedAt: 1700000000000,
      },
      {
        itemId: "dec-open",
        title: "Answer by phone",
        reason: "Urgent questions",
        status: "open",
        evidenceLinks: [],
        updatedAt: 1700000000000,
      },
      {
        itemId: "dec-skip",
        title: "Drop fax",
        reason: "",
        status: "dismissed",
        evidenceLinks: [],
        updatedAt: 1700000000000,
      },
    ];
    let serverItems: BotDashboardDecision[] = [...initialItems];
    let serverVersion = "ver-1";
    const gate: { release: () => void } = { release: () => undefined };
    let getCount = 0;
    const sent: Array<Record<string, unknown>> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://localhost");
      if (init?.method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/decisions") {
        const body = JSON.parse(String(init.body)) as {
          expectedDecisionsVersion?: string;
          decisionItems: Array<
            Pick<BotDashboardDecision, "itemId" | "title" | "status"> &
              Partial<Pick<BotDashboardDecision, "reason" | "evidenceLinks">>
          >;
        };
        sent.push(body);
        serverItems = body.decisionItems.map((item) => ({
          itemId: item.itemId,
          title: item.title,
          status: item.status,
          reason: item.reason ?? "",
          evidenceLinks: item.evidenceLinks ?? [],
          updatedAt: 1700000002000,
        }));
        serverVersion = "ver-2";
        return jsonResp({
          botId: "bot-1",
          decisionItems: serverItems,
          decisionsVersion: serverVersion,
        });
      }
      getCount += 1;
      if (getCount === 2) {
        await new Promise<void>((resolve) => {
          gate.release = resolve;
        });
      }
      return jsonResp({
        ...makeEmptyDashboard("bot-1"),
        decisionItems: serverItems,
        decisionsVersion: serverVersion,
      });
    });

    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-dashboard-decision-dec-open");

    expect(screen.getByTestId("bot-dashboard-decision-status-dec-done").textContent).toBe("확정");
    expect(screen.getByTestId("bot-dashboard-decision-status-dec-skip").textContent).toBe("닫음");
    const confirmBtn = screen.getByTestId("bot-dashboard-decision-confirm-dec-open");
    expect(confirmBtn.textContent).toBe("확정하기");

    serverItems = [
      ...initialItems,
      {
        itemId: "dec-added",
        title: "Reply in Korean",
        reason: "Local applicants",
        status: "open",
        evidenceLinks: [{ kind: "bot_page", targetId: "pg-1", label: "Guide", verified: false }],
        updatedAt: 1700000001000,
      },
    ];
    serverVersion = "ver-added";

    fireEvent.click(confirmBtn);
    fireEvent.click(confirmBtn);
    await waitFor(() => expect(getCount).toBe(2));
    await act(async () => {
      gate.release();
    });

    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-decision-status-dec-open").textContent).toBe("확정"),
    );
    expect(screen.queryByTestId("bot-dashboard-decision-confirm-dec-open")).toBeNull();
    expect(screen.getByTestId("bot-dashboard-decision-dec-added")).toBeTruthy();
    expect(sent).toHaveLength(1);
    expect(sent[0]).toEqual({
      expectedDecisionsVersion: "ver-added",
      decisionItems: [
        {
          itemId: "dec-done",
          title: "Close applications",
          reason: "Review takes ten days",
          status: "resolved",
          evidenceLinks: deadlineEvidence,
        },
        {
          itemId: "dec-open",
          title: "Answer by phone",
          reason: "Urgent questions",
          status: "resolved",
          evidenceLinks: [],
        },
        {
          itemId: "dec-skip",
          title: "Drop fax",
          reason: "",
          status: "dismissed",
          evidenceLinks: [],
        },
        {
          itemId: "dec-added",
          title: "Reply in Korean",
          reason: "Local applicants",
          status: "open",
          evidenceLinks: [{ kind: "bot_page", targetId: "pg-1", label: "Guide", verified: false }],
        },
      ],
    });
  });

  it("blocks writes when the latest list fails, disappears, changes, or conflicts, while preserving draft input", async () => {
    useLocaleStore.setState({ language: "ko" });
    const baseItem = {
      itemId: "dec-1",
      title: "Answer by phone",
      reason: "Urgent",
      status: "open" as const,
      evidenceLinks: [],
      updatedAt: 1700000000000,
    };
    let serverItems: Array<Record<string, unknown>> = [baseItem];
    let serverVersion = "v1";
    let failGet = false;
    let conflictNextPost = false;
    let postCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://localhost");
      if (init?.method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/decisions") {
        postCount += 1;
        if (conflictNextPost) {
          conflictNextPost = false;
          serverItems = [{ ...baseItem, title: "Updated elsewhere" }];
          serverVersion = "v2";
          return jsonResp(
            { error: { code: "dashboard_decisions_conflict", message: "Changed" } },
            409,
          );
        }
        return jsonResp({
          botId: "bot-1",
          decisionItems: serverItems,
          decisionsVersion: serverVersion,
        });
      }
      if (failGet) {
        throw new TypeError("Failed to fetch");
      }
      return jsonResp({
        ...makeEmptyDashboard("bot-1"),
        decisionItems: serverItems,
        decisionsVersion: serverVersion,
      });
    });

    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-dashboard-decision-confirm-dec-1");

    const draftInput = screen.getByTestId("bot-dashboard-decision-title-input") as HTMLInputElement;
    fireEvent.change(draftInput, { target: { value: "Keep this draft" } });

    failGet = true;
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-confirm-dec-1"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain("Failed to fetch"),
    );
    expect(postCount).toBe(0);
    expect(draftInput.value).toBe("Keep this draft");

    failGet = false;
    conflictNextPost = true;
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-confirm-dec-1"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain(
        "다른 곳에서 결정 항목이 바뀌었어요",
      ),
    );
    expect(postCount).toBe(1);
    expect(draftInput.value).toBe("Keep this draft");
    await screen.findByText("Updated elsewhere");

    serverItems = [];
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-confirm-dec-1"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain(
        "그 사이 없어진 항목이에요",
      ),
    );
    expect(postCount).toBe(1);
    expect(screen.queryByTestId("bot-dashboard-decision-dec-1")).toBeNull();
    expect(draftInput.value).toBe("Keep this draft");
  });

  it("hides confirm buttons when readOnly or after a readonly mobile 403 refusal", async () => {
    useLocaleStore.setState({ language: "ko" });
    const openItem = {
      itemId: "dec-ro",
      title: "Approve schedule",
      reason: "",
      status: "open" as const,
      evidenceLinks: [],
      updatedAt: 1700000000000,
    };
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://localhost");
      if (init?.method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/decisions") {
        const resp = jsonResp(
          {
            error: {
              code: "forbidden",
              message: "This endpoint is not permitted for this mobile session.",
            },
          },
          403,
        );
        Object.defineProperty(resp, "url", { value: url.toString() });
        return resp;
      }
      return jsonResp({
        ...makeEmptyDashboard("bot-1"),
        decisionItems: [openItem],
        decisionsVersion: "v1",
      });
    });

    const firstRender = renderWithClient(
      <BotDashboardPanel botId="bot-1" readOnly />,
      createMockClient(),
    );
    await screen.findByTestId("bot-dashboard-decision-dec-ro");
    expect(screen.queryByTestId("bot-dashboard-decision-confirm-dec-ro")).toBeNull();
    expect(screen.getByTestId("bot-dashboard-decision-status-dec-ro").textContent).toBe(
      "정하기 전",
    );
    firstRender.unmount();

    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());
    const confirmBtn = await screen.findByTestId("bot-dashboard-decision-confirm-dec-ro");
    fireEvent.click(confirmBtn);
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toBe(VIEW_ONLY_CHANGE_REASON),
    );
    expect(useConnectionStore.getState().viewOnly).toBe(true);
    expect(screen.queryByTestId("bot-dashboard-decision-confirm-dec-ro")).toBeNull();
    expect(screen.getByTestId("bot-dashboard-decision-status-dec-ro").textContent).toBe(
      "정하기 전",
    );
  });

  it("wires preview, confirm with requestId, metrics (null vs 0, invalid number rejected), decisions, starter-draft, diagnostics, delete, restore, and confirmed revoke", async () => {
    let state: Record<string, unknown> = makeEmptyDashboard("bot-1");
    const calls: string[] = [];
    let lastConfirmBody: Record<string, unknown> | null = null;
    let revokeRequests = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      calls.push(`${method} ${url.pathname}`);

      if (method === "GET" && url.pathname === "/api/bots/bot-1/dashboard") {
        if (state.revoked === true) {
          return jsonResp({ error: { code: "dashboard_revoked", message: "Revoked" } }, 410);
        }
        return jsonResp(state);
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/starter-draft") {
        return jsonResp({
          draft: "Existing\nSummarize today's progress",
          mode: "append",
          preservedExistingDraft: true,
          autoSend: false,
          sent: false,
          runCreated: false,
          sideEffects: 0,
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/preview") {
        const body = JSON.parse(String(init?.body ?? "{}")) as {
          goal: string;
          milestones: Array<{ title: string; status?: string }>;
        };
        const preview = {
          goal: body.goal,
          milestones: body.milestones.map((m, idx) => ({
            milestoneId: `ms-${idx + 1}`,
            title: m.title,
            status: m.status ?? "planned",
            evidenceLinks: [],
            codingComplete: false,
            completionTruth: "bot_milestone",
          })),
          widgets: [],
          staleAfterSec: 3600,
          starterQuestions: [],
          previewSha256: "b".repeat(64),
          generatedAt: 1700000001000,
          previewOnly: true,
          confirmed: false,
          countsAsApproval: false,
        };
        state = {
          ...state,
          state: "preview",
          goal: body.goal,
          milestones: preview.milestones,
          preview,
        };
        return jsonResp({
          botId: "bot-1",
          preview,
          confirmedVersion: 0,
          requiresExplicitConfirm: true,
          runCreated: false,
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/confirm") {
        lastConfirmBody = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        const currentPreview = state.preview as Record<string, unknown>;
        const confirmed = {
          goal: currentPreview.goal,
          milestones: currentPreview.milestones,
          widgets: [],
          staleAfterSec: 3600,
          starterQuestions: [],
          layoutSha256: "c".repeat(64),
          version: 1,
          confirmedAt: 1700000002000,
          confirmedBy: "desktop_owner:local-human",
          requestId: String(lastConfirmBody.requestId ?? "req-1"),
          codingComplete: false,
          completionTruth: "bot_milestone",
        };
        state = {
          ...state,
          state: "confirmed",
          preview: null,
          confirmed,
          confirmedVersion: 1,
          freshness: "fresh",
        };
        return jsonResp({
          botId: "bot-1",
          confirmed,
          confirmedVersion: 1,
          confirmedAt: 1700000002000,
          requestId: String(lastConfirmBody.requestId ?? "req-1"),
          idempotentReplay: false,
          codingComplete: false,
          completionTruth: "bot_milestone",
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/metrics") {
        const metrics = [
          {
            metricId: "errors",
            label: "Errors",
            value: 0,
            valueState: "known",
            isZero: true,
            unit: "cnt",
            updatedAt: 1700000003000,
            staleAfterSec: 3600,
            freshness: "fresh",
            stale: false,
          },
          {
            metricId: "latency",
            label: "Latency",
            value: null,
            valueState: "unknown",
            isZero: false,
            unit: "ms",
            updatedAt: null,
            staleAfterSec: 3600,
            freshness: "unknown",
            stale: false,
          },
        ];
        state = { ...state, metrics };
        return jsonResp({
          botId: "bot-1",
          metrics,
          deduplicatedEvents: 0,
          freshness: "fresh",
          stale: false,
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/decisions") {
        const decisionItems = [
          {
            itemId: "dec-1",
            title: "Ship canary first",
            reason: "Lower risk",
            status: "open",
            evidenceLinks: [],
            updatedAt: 1700000004000,
          },
        ];
        state = { ...state, decisionItems };
        return jsonResp({ botId: "bot-1", decisionItems });
      }
      if (method === "GET" && url.pathname === "/api/bots/bot-1/dashboard/diagnostics") {
        return jsonResp({
          botId: "bot-1",
          state: state.state,
          confirmedVersion: 1,
          freshness: "fresh",
          stale: false,
          codingComplete: false,
          secretsRedacted: true,
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/delete") {
        state = {
          botId: "bot-1",
          starterQuestions: [],
          confirmedVersion: 1,
          codingComplete: false,
          state: "deleted",
          deletedAt: 1700000005000,
          canRestore: true,
          dashboard: null,
        };
        return jsonResp({
          ok: true,
          botId: "bot-1",
          state: "deleted",
          deletedAt: 1700000005000,
          canRestore: true,
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/restore") {
        state = {
          ...makeEmptyDashboard("bot-1"),
          state: "confirmed",
          goal: "Ship v2",
          confirmedVersion: 1,
        };
        return jsonResp({ ok: true, botId: "bot-1", restored: true, confirmedVersion: 1 });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/revoke") {
        revokeRequests += 1;
        state = { revoked: true };
        return jsonResp({ ok: true, botId: "bot-1", revoked: true, revokedAt: 1700000006000 });
      }
      return jsonResp({ error: { code: "not_found" } }, 404);
    });

    const onApplyStarterDraft = vi.fn();
    renderWithClient(
      <BotDashboardPanel
        botId="bot-1"
        currentDraft="Existing"
        onApplyStarterDraft={onApplyStarterDraft}
      />,
      createMockClient(),
    );

    await screen.findByTestId("bot-dashboard-empty");

    fireEvent.click(screen.getByTestId("bot-dashboard-starter-q-1"));
    await waitFor(() =>
      expect(onApplyStarterDraft).toHaveBeenCalledWith("Existing\nSummarize today's progress"),
    );

    fireEvent.change(screen.getByTestId("bot-dashboard-goal-input"), {
      target: { value: "Ship v2" },
    });
    fireEvent.change(screen.getByTestId("bot-dashboard-milestone-input"), {
      target: { value: "Beta" },
    });
    fireEvent.click(screen.getByTestId("bot-dashboard-preview-btn"));
    await screen.findByTestId("bot-dashboard-preview-box");

    fireEvent.click(screen.getByTestId("bot-dashboard-confirm-btn"));
    await screen.findByTestId("bot-dashboard-view-confirmed");
    expect(typeof (lastConfirmBody as { requestId?: unknown } | null)?.requestId).toBe("string");

    fireEvent.change(screen.getByTestId("bot-dashboard-metric-id-input"), {
      target: { value: "bad_metric" },
    });
    fireEvent.change(screen.getByTestId("bot-dashboard-metric-value-input"), {
      target: { value: "not-a-number" },
    });
    fireEvent.click(screen.getByTestId("bot-dashboard-metric-submit-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain("valid number"),
    );

    fireEvent.change(screen.getByTestId("bot-dashboard-metric-id-input"), {
      target: { value: "errors" },
    });
    fireEvent.change(screen.getByTestId("bot-dashboard-metric-value-input"), {
      target: { value: "0" },
    });
    fireEvent.click(screen.getByTestId("bot-dashboard-metric-submit-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("bot-dashboard-metric-errors").textContent).toContain(
        "0 cnt · known",
      );
      expect(screen.getByTestId("bot-dashboard-metric-latency").textContent).toContain(
        "— · unknown",
      );
    });

    fireEvent.change(screen.getByTestId("bot-dashboard-decision-title-input"), {
      target: { value: "Ship canary first" },
    });
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-submit-btn"));
    await screen.findByTestId("bot-dashboard-decision-dec-1");

    fireEvent.click(screen.getByTestId("bot-dashboard-diagnostics-btn"));
    await screen.findByTestId("bot-dashboard-diagnostics-panel");

    fireEvent.click(screen.getByTestId("bot-dashboard-delete-btn"));
    await screen.findByTestId("bot-dashboard-deleted");

    fireEvent.click(screen.getByTestId("bot-dashboard-restore-btn"));
    await screen.findByTestId("bot-dashboard-view-confirmed");

    fireEvent.click(screen.getByTestId("bot-dashboard-revoke-btn"));
    await screen.findByTestId("bot-dashboard-revoke-confirm-box");
    expect(revokeRequests).toBe(0);

    fireEvent.click(screen.getByTestId("bot-dashboard-revoke-confirm-btn"));
    await screen.findByTestId("bot-dashboard-revoked");
    expect(revokeRequests).toBe(1);
  });

  it("blocks dashboard preview submission until a milestone is entered", async () => {
    const previewBodies: Array<Record<string, unknown>> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://localhost");
      if (init?.method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/preview") {
        const body = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        previewBodies.push(body);
        return jsonResp({
          botId: "bot-1",
          preview: {
            goal: body.goal,
            milestones: [
              {
                milestoneId: "m-1",
                title: "Beta",
                status: "planned",
                evidenceLinks: [],
                codingComplete: false,
                completionTruth: "bot_milestone",
              },
            ],
            widgets: [],
            staleAfterSec: 3600,
            starterQuestions: [],
            previewSha256: "f".repeat(64),
            generatedAt: 1700000001000,
            previewOnly: true,
            confirmed: false,
            countsAsApproval: false,
          },
          confirmedVersion: 0,
          requiresExplicitConfirm: true,
          runCreated: false,
        });
      }
      return jsonResp(makeEmptyDashboard("bot-1"));
    });

    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-dashboard-empty");

    fireEvent.change(screen.getByTestId("bot-dashboard-goal-input"), {
      target: { value: "Ship v2" },
    });
    const previewBtn = screen.getByTestId("bot-dashboard-preview-btn") as HTMLButtonElement;
    expect(previewBtn.disabled).toBe(true);
    expect(screen.getByTestId("bot-dashboard-milestone-hint")).toBeTruthy();
    fireEvent.submit(screen.getByTestId("bot-dashboard-preview-form"));
    expect(previewBodies).toHaveLength(0);

    fireEvent.change(screen.getByTestId("bot-dashboard-milestone-input"), {
      target: { value: "Beta" },
    });
    expect(previewBtn.disabled).toBe(false);
    expect(screen.queryByTestId("bot-dashboard-milestone-hint")).toBeNull();
    fireEvent.click(previewBtn);
    await waitFor(() => expect(previewBodies).toHaveLength(1));
    expect(previewBodies[0]).toEqual({
      goal: "Ship v2",
      milestones: [{ title: "Beta", status: "planned" }],
    });
  });
});

describe("BotMemoryPanel and memory API", () => {
  it("handles 409 conflict->confirm->retry save, quarantined approval without editedTitle/editedBody, forget confirm, expire, and pack", async () => {
    let notes = [
      makeNote({ noteId: "note-1", title: "Active note", status: "active", rev: 1 }),
      makeNote({
        noteId: "note-2",
        title: "Quarantined proposal",
        status: "quarantined",
        provenance: "bot_proposed",
        sourceTaint: 1,
        rev: 1,
      }),
    ];
    let approveBody: Record<string, unknown> | null = null;
    let forgetRequests = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";

      if (method === "GET" && url.pathname === "/api/bots/bot-1/memory") {
        return jsonResp({ botId: "bot-1", notes, items: notes });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/memory") {
        const body = JSON.parse(String(init?.body ?? "{}")) as { title: string; body: string };
        const created = makeNote({ noteId: "note-3", title: body.title, body: body.body, rev: 1 });
        notes = [...notes, created];
        return jsonResp({ note: created, memoryGeneration: 2 }, 201);
      }
      if (method === "PATCH" && url.pathname === "/api/bots/bot-1/memory/note-1") {
        const body = JSON.parse(String(init?.body ?? "{}")) as {
          expectedRev: number;
          title: string;
          body: string;
        };
        if (body.expectedRev !== 2) {
          notes = notes.map((n) =>
            n.noteId === "note-1" ? { ...n, rev: 2, body: "Server updated body" } : n,
          );
          return jsonResp(
            { error: { code: "memory_revision_conflict", message: "Revision conflict" } },
            409,
          );
        }
        const updated = makeNote({
          ...notes[0],
          rev: 3,
          title: body.title,
          body: body.body,
        });
        notes = notes.map((n) => (n.noteId === "note-1" ? updated : n));
        return jsonResp({ note: updated, memoryGeneration: 3 });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/memory/note-2/approve") {
        approveBody = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        notes = notes.map((n) =>
          n.noteId === "note-2" ? { ...n, status: "active", provenance: "verified", rev: 2 } : n,
        );
        return jsonResp({ note: notes[1], memoryGeneration: 4 });
      }
      if (method === "DELETE" && url.pathname === "/api/bots/bot-1/memory/note-3") {
        forgetRequests += 1;
        notes = notes.filter((n) => n.noteId !== "note-3");
        return jsonResp({
          ok: true,
          botId: "bot-1",
          noteId: "note-3",
          tombstoneRev: 2,
          forgottenAt: 1700000010000,
          memoryGeneration: 5,
        });
      }
      if (method === "POST" && url.pathname === "/api/bots/bot-1/memory/expire") {
        return jsonResp({
          ok: true,
          botId: "bot-1",
          expiredCount: 1,
          expiredNoteIds: ["old-1"],
          memoryGeneration: 6,
        });
      }
      if (method === "GET" && url.pathname === "/api/bots/bot-1/memory/pack") {
        return jsonResp({
          botId: "bot-1",
          generatedAt: 1700000011000,
          memoryGeneration: 6,
          notes: [],
          renderedText: "# Memory Pack",
          totalBytes: 13,
          estimatedTokens: 4,
          memoryTokenCap: null,
          memoryPackSha256: "d".repeat(64),
          renderedSha256: "e".repeat(64),
          skippedNoteIds: [],
        });
      }
      return jsonResp({ error: { code: "not_found" } }, 404);
    });

    renderWithClient(<BotMemoryPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-memory-item-note-1");

    expect(screen.queryByTestId("bot-memory-edit-btn-note-2")).toBeNull();
    expect(screen.getByTestId("bot-memory-quarantined-badge-note-2")).toBeTruthy();

    fireEvent.change(screen.getByTestId("bot-memory-title-input"), {
      target: { value: "New note" },
    });
    fireEvent.change(screen.getByTestId("bot-memory-body-input"), {
      target: { value: "New body" },
    });
    fireEvent.click(screen.getByTestId("bot-memory-add-btn"));
    await screen.findByTestId("bot-memory-item-note-3");

    fireEvent.click(screen.getByTestId("bot-memory-edit-btn-note-1"));
    fireEvent.change(screen.getByTestId("bot-memory-edit-body-input"), {
      target: { value: "Edited draft kept on conflict" },
    });
    fireEvent.click(screen.getByTestId("bot-memory-save-btn"));
    await screen.findByTestId("bot-memory-conflict-box");
    expect((screen.getByTestId("bot-memory-edit-body-input") as HTMLTextAreaElement).value).toBe(
      "Edited draft kept on conflict",
    );

    fireEvent.click(screen.getByTestId("bot-memory-conflict-confirm-btn"));
    fireEvent.click(screen.getByTestId("bot-memory-save-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-memory-item-note-1").textContent).toContain(
        "Edited draft kept on conflict",
      ),
    );

    fireEvent.click(screen.getByTestId("bot-memory-approve-btn-note-2"));
    await waitFor(() => expect(screen.queryByTestId("bot-memory-approve-btn-note-2")).toBeNull());
    expect(approveBody).not.toBeNull();
    expect("editedTitle" in (approveBody ?? {})).toBe(false);
    expect("editedBody" in (approveBody ?? {})).toBe(false);

    fireEvent.click(screen.getByTestId("bot-memory-forget-btn-note-3"));
    expect(forgetRequests).toBe(0);
    fireEvent.click(screen.getByTestId("bot-memory-forget-confirm-btn-note-3"));
    await waitFor(() => expect(screen.queryByTestId("bot-memory-item-note-3")).toBeNull());
    expect(forgetRequests).toBe(1);

    fireEvent.click(screen.getByTestId("bot-memory-expire-btn"));
    await waitFor(() => expect(screen.getByTestId("bot-memory-notice").textContent).toContain("1"));

    fireEvent.click(screen.getByTestId("bot-memory-pack-btn"));
    await screen.findByTestId("bot-memory-pack-preview");
  });

  it("drops a remotely revoked note even when the refetch fails and keeps the other bots' notes", async () => {
    let online = true;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      if (!online) return jsonResp({ error: { code: "unavailable", message: "down" } }, 503);
      const botId = new URL(String(input), "http://127.0.0.1:4317").pathname.split("/")[3];
      const notes = [
        makeNote({ botId, noteId: "keep", title: `${botId} kept`, provenance: "verified" }),
        makeNote({ botId, noteId: "gone", title: `${botId} revoked` }),
      ];
      return jsonResp({ botId, notes, items: notes });
    });
    const { queryClient } = renderWithClient(
      <>
        <BotMemoryPanel botId="bot-1" />
        <BotMemoryPanel botId="bot-2" />
      </>,
    );
    await screen.findByText("bot-1 revoked");
    await screen.findByText("bot-2 revoked");
    expect(screen.getAllByTestId("bot-memory-item-keep")[0]?.textContent).toContain(
      "Source: verified · Status: active",
    );

    online = false;
    await syncRemoteBotMemory(queryClient, "bot-1", new Set(["gone"]));

    await waitFor(() => expect(screen.queryByText("bot-1 revoked")).toBeNull());
    expect(screen.getByText("bot-1 kept")).toBeTruthy();
    expect(screen.getByText("bot-2 revoked")).toBeTruthy();
  });

  it("drops a revoked note and refreshes the forgotten list without changing its shape", async () => {
    const kept = makeNote({ noteId: "keep", title: "Kept note" });
    const revoked = makeNote({ noteId: "gone", title: "Revoked note" });
    let online = true;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      online
        ? jsonResp({ botId: "bot-1", notes: [kept, revoked], items: [kept, revoked] })
        : jsonResp({ error: { code: "unavailable", message: "down" } }, 503),
    );
    const { queryClient } = renderWithClient(<BotMemoryPanel botId="bot-1" />);
    await screen.findByText("Revoked note");
    const forgottenKey = ["bot-memory", "bot-1", "forgotten", 2];
    const forgotten = { notes: [{ noteId: "gone" }], backups: [], unreadable: 0 };
    queryClient.setQueryData(forgottenKey, forgotten);

    online = false;
    await syncRemoteBotMemory(queryClient, "bot-1", new Set(["gone"]));

    await waitFor(() => expect(screen.queryByText("Revoked note")).toBeNull());
    expect(screen.getByText("Kept note")).toBeTruthy();
    expect(queryClient.getQueryData(forgottenKey)).toEqual(forgotten);
    expect(queryClient.getQueryState(forgottenKey)?.isInvalidated).toBe(true);
  });

  it("keeps a revoked note absent when the first list request answers after the revoke", async () => {
    const kept = makeNote({ noteId: "keep", title: "Kept note" });
    const revoked = makeNote({ noteId: "gone", title: "Revoked note" });
    const list = (notes: readonly unknown[]) => jsonResp({ botId: "bot-1", notes, items: notes });
    const pending: ((response: Response) => void)[] = [];
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(() =>
        fetchMock.mock.calls.length === 1
          ? new Promise<Response>((resolve) => pending.push(resolve))
          : Promise.resolve(list([kept])),
      );
    const { queryClient } = renderWithClient(<BotMemoryPanel botId="bot-1" />);
    await waitFor(() => expect(pending).toHaveLength(1));

    const synced = syncRemoteBotMemory(queryClient, "bot-1", new Set(["gone"]));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    await act(async () => {
      pending[0]?.(list([kept, revoked]));
      await synced;
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(await screen.findByText("Kept note")).toBeTruthy();
    expect(screen.queryByText("Revoked note")).toBeNull();
  });

  it("preserves scopeRef, sourceRef, and expiresAt when editing and syncs latest metadata after conflict confirm", async () => {
    let notes = [
      makeNote({
        noteId: "meta-1",
        rev: 1,
        title: "Scoped note",
        body: "Initial body",
        scopeRef: "project:alpha",
        sourceRef: "run:42",
        expiresAt: 1800000000000,
      }),
    ];
    const patches: Array<Record<string, unknown>> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (method === "GET" && url.pathname === "/api/bots/bot-1/memory") {
        return jsonResp({ botId: "bot-1", notes, items: notes });
      }
      if (method === "PATCH" && url.pathname === "/api/bots/bot-1/memory/meta-1") {
        const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        patches.push(body);
        if (body.expectedRev !== 2) {
          notes = [
            makeNote({
              ...notes[0],
              rev: 2,
              body: "Remote update",
              scopeRef: "project:beta",
              sourceRef: "run:99",
              expiresAt: 1900000000000,
            }),
          ];
          return jsonResp(
            { error: { code: "memory_revision_conflict", message: "Revision conflict" } },
            409,
          );
        }
        notes = [makeNote({ ...notes[0], rev: 3, ...body })];
        return jsonResp({ note: notes[0], memoryGeneration: 3 });
      }
      return jsonResp({ error: { code: "not_found" } }, 404);
    });

    renderWithClient(<BotMemoryPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-memory-item-meta-1");

    fireEvent.click(screen.getByTestId("bot-memory-edit-btn-meta-1"));
    fireEvent.change(screen.getByTestId("bot-memory-edit-body-input"), {
      target: { value: "Edited body" },
    });
    fireEvent.click(screen.getByTestId("bot-memory-save-btn"));
    await screen.findByTestId("bot-memory-conflict-box");
    expect(patches[0]).toMatchObject({
      expectedRev: 1,
      body: "Edited body",
      scopeRef: "project:alpha",
      sourceRef: "run:42",
      expiresAt: 1800000000000,
    });

    fireEvent.click(screen.getByTestId("bot-memory-conflict-confirm-btn"));
    fireEvent.click(screen.getByTestId("bot-memory-save-btn"));
    await waitFor(() => expect(patches).toHaveLength(2));
    expect(patches[1]).toMatchObject({
      expectedRev: 2,
      body: "Edited body",
      scopeRef: "project:beta",
      sourceRef: "run:99",
      expiresAt: 1900000000000,
    });
  });

  it("omits an expired expiresAt on edit while preserving a future expiresAt", async () => {
    const now = Date.now();
    const pastExpiresAt = now - 60_000;
    const futureExpiresAt = now + 3_600_000;
    let notes = [
      makeNote({
        noteId: "expired-1",
        rev: 1,
        title: "Expired note",
        body: "Old body",
        status: "expired",
        expiresAt: pastExpiresAt,
      }),
      makeNote({
        noteId: "active-1",
        rev: 1,
        title: "Active expiring note",
        body: "Keep ttl",
        status: "active",
        expiresAt: futureExpiresAt,
      }),
    ];
    const patches: Array<{ path: string; body: Record<string, unknown> }> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (method === "GET" && url.pathname === "/api/bots/bot-1/memory") {
        return jsonResp({ botId: "bot-1", notes, items: notes });
      }
      if (method === "PATCH") {
        const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        patches.push({ path: url.pathname, body });
        const noteId = url.pathname.split("/").pop() ?? "";
        const updated = makeNote({
          ...notes.find((n) => n.noteId === noteId),
          rev: 2,
          title: String(body.title),
          body: String(body.body),
          expiresAt: "expiresAt" in body ? body.expiresAt : null,
        });
        notes = notes.map((n) => (n.noteId === noteId ? updated : n));
        return jsonResp({ note: updated, memoryGeneration: patches.length + 1 });
      }
      return jsonResp({ error: { code: "not_found" } }, 404);
    });

    renderWithClient(<BotMemoryPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-memory-item-expired-1");

    fireEvent.click(screen.getByTestId("bot-memory-edit-btn-expired-1"));
    fireEvent.change(screen.getByTestId("bot-memory-edit-body-input"), {
      target: { value: "Revived body" },
    });
    fireEvent.click(screen.getByTestId("bot-memory-save-btn"));
    await waitFor(() => expect(patches).toHaveLength(1));
    expect("expiresAt" in (patches[0]?.body ?? {})).toBe(false);

    fireEvent.click(screen.getByTestId("bot-memory-edit-btn-active-1"));
    fireEvent.change(screen.getByTestId("bot-memory-edit-body-input"), {
      target: { value: "Updated ttl body" },
    });
    fireEvent.click(screen.getByTestId("bot-memory-save-btn"));
    await waitFor(() => expect(patches).toHaveLength(2));
    expect(patches[1]?.body.expiresAt).toBe(futureExpiresAt);
  });

  it("sends expectedDecisionsVersion when adding a decision, retries once on 409 conflict, and preserves the draft when conflicts persist", async () => {
    let version = "v1";
    let items: Array<Record<string, unknown>> = [
      {
        itemId: "dec-a",
        title: "Keep existing",
        reason: "",
        status: "open",
        evidenceLinks: [],
        updatedAt: 1700000000000,
      },
    ];
    const sent: Array<{
      expectedDecisionsVersion?: string;
      decisionItems: Array<{ itemId?: string; title: string }>;
    }> = [];
    let forceConflict = 1;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://localhost");
      if (init?.method === "POST" && url.pathname === "/api/bots/bot-1/dashboard/decisions") {
        const body = JSON.parse(String(init.body));
        sent.push(body);
        if (forceConflict > 0) {
          forceConflict -= 1;
          version = "v2";
          items = [
            ...items,
            {
              itemId: "dec-b",
              title: "Added from other device",
              reason: "",
              status: "open",
              evidenceLinks: [],
              updatedAt: 1700000001000,
            },
          ];
          return jsonResp(
            {
              error: {
                code: "dashboard_decisions_conflict",
                message: "Dashboard decisions changed since they were read",
              },
            },
            409,
          );
        }
        version = "v3";
        items = body.decisionItems.map((item: object) => ({
          reason: "",
          evidenceLinks: [],
          ...item,
          updatedAt: 1700000002000,
        }));
        return jsonResp({ botId: "bot-1", decisionItems: items, decisionsVersion: version });
      }
      return jsonResp({
        ...makeEmptyDashboard("bot-1"),
        decisionItems: items,
        decisionsVersion: version,
      });
    });

    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());
    await screen.findByTestId("bot-dashboard-decision-dec-a");

    const title = screen.getByTestId("bot-dashboard-decision-title-input") as HTMLInputElement;
    fireEvent.change(title, { target: { value: "My new decision" } });
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-submit-btn"));

    await screen.findByText("My new decision");
    expect(sent).toHaveLength(2);
    expect(sent[0]?.expectedDecisionsVersion).toBe("v1");
    expect(sent[1]?.expectedDecisionsVersion).toBe("v2");
    expect(sent[1]?.decisionItems.map((item) => item.title)).toEqual([
      "Keep existing",
      "Added from other device",
      "My new decision",
    ]);

    forceConflict = 10;
    fireEvent.change(title, { target: { value: "Draft stays on repeated conflict" } });
    fireEvent.click(screen.getByTestId("bot-dashboard-decision-submit-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-dashboard-status").textContent).toContain(
        "Decisions were updated elsewhere",
      ),
    );
    expect(title.value).toBe("Draft stays on repeated conflict");
  });

  it("renders other decisions when one item has an unknown status and badges only that item as unknown", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResp({
        ...makeEmptyDashboard("bot-1"),
        decisionsVersion: "v-unknown",
        decisionItems: [
          {
            itemId: "dec-known",
            title: "Known resolved item",
            reason: "",
            status: "resolved",
            evidenceLinks: [],
            updatedAt: 1700000000000,
          },
          {
            itemId: "dec-future",
            title: "Future server status item",
            reason: "Added by newer server",
            status: "deferred",
            evidenceLinks: [],
            updatedAt: 1700000001000,
          },
        ],
      }),
    );

    renderWithClient(<BotDashboardPanel botId="bot-1" />, createMockClient());

    await screen.findByText("Known resolved item");
    expect(screen.getByTestId("bot-dashboard-decision-status-dec-known").textContent).toBe(
      "Confirmed",
    );
    expect(screen.getByText("Future server status item")).toBeTruthy();
    expect(screen.getByTestId("bot-dashboard-decision-status-dec-future").textContent).toBe(
      "Unknown status",
    );
    expect(screen.queryByTestId("bot-dashboard-decision-confirm-dec-future")).toBeNull();
  });
});
