import type { InboxItem, TriageDecisionResponse, WorkSummary } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TriageCard } from "@/components/inbox/triage-card";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { normalizeTriageDecisionResponse } from "@/lib/api/automations-api";
import { createMockClient } from "@/lib/api/mock";

const TRIAGE_ITEM: InboxItem = {
  id: "triage:p-storefront:55",
  kind: "triage",
  priority: "normal",
  notify: "automation",
  projectId: "p-storefront",
  sessionId: null,
  threadId: null,
  itemId: null,
  requestId: null,
  status: "open",
  title: "Should I take this on? #55 Race condition",
  body: "Ready for an agent session.",
  createdAt: "2026-12-01T00:00:00.000Z",
  updatedAt: "2026-12-01T00:00:00.000Z",
  resolvedAt: null,
  issue: {
    number: 55,
    title: "Race condition",
    url: "https://github.com/example/repo/issues/55",
  },
  pr: null,
  automationRunId: null,
  resolution: null,
};

const EXISTING_WORK: WorkSummary = {
  kind: "session",
  id: "s-active-55",
  sessionId: "s-active-55",
  projectId: "p-storefront",
  startedBy: { kind: "user" },
  purpose: "#55 Race condition",
  workKey: "issue:55",
  scope: { projectId: "p-storefront" },
  progress: null,
  status: "running",
  startedAt: "2026-12-01T00:00:00.000Z",
};

async function renderTriageCard(
  acceptTriage: CodeDenClient["automations"]["acceptTriage"],
  item: InboxItem = TRIAGE_ITEM,
) {
  const base = createMockClient();
  const client: CodeDenClient = {
    ...base,
    automations: {
      ...base.automations,
      acceptTriage,
    },
  };
  const root = createRootRoute();
  const indexRoute = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => <TriageCard item={item} />,
  });
  const sessionRoute = createRoute({
    getParentRoute: () => root,
    path: "/sessions/$sessionId",
    component: function SessionTarget() {
      const { sessionId } = sessionRoute.useParams();
      return <div data-testid="opened-session">{sessionId}</div>;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([indexRoute, sessionRoute]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  const rendered = render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <RouterProvider router={router} />
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByTestId("triage-card");
  return rendered;
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("TriageCard conflict handling", () => {
  it("shows existing session and inline Wait/Join/Skip/Force controls without broken inbox conflict toast", async () => {
    const warnSpy = vi.spyOn(toast, "warning");
    const successSpy = vi.spyOn(toast, "success");
    const acceptTriage = vi.fn<CodeDenClient["automations"]["acceptTriage"]>(
      async (_itemId, req): Promise<TriageDecisionResponse> => {
        if (!req?.conflict) {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "conflict", existing: [EXISTING_WORK] },
          };
        }
        if (req.conflict.resolution === "wait") {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "queued", sessionId: "s-queued-55", behind: ["s-active-55"] },
          };
        }
        if (req.conflict.resolution === "join") {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "joined", sessionId: "s-active-55" },
          };
        }
        if (req.conflict.resolution === "skip") {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "skipped" },
          };
        }
        return {
          item: { ...TRIAGE_ITEM, status: "resolved" },
          start: { status: "started", sessionId: "s-forced-55" },
        };
      },
    );

    await renderTriageCard(acceptTriage);
    fireEvent.click(screen.getByRole("button", { name: /Take it on/ }));

    const conflictPanel = await screen.findByTestId("triage-conflict-panel");
    expect(conflictPanel.textContent).toContain("#55 Race condition");
    expect(screen.getByRole("button", { name: "Open session" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Wait" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Join" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Skip" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Force" })).toBeTruthy();

    for (const call of warnSpy.mock.calls) {
      expect(JSON.stringify(call)).not.toContain("Decide on the conflict card in your inbox.");
    }

    fireEvent.click(screen.getByRole("button", { name: "Skip" }));
    await waitFor(() =>
      expect(acceptTriage).toHaveBeenCalledWith(TRIAGE_ITEM.id, {
        conflict: { resolution: "skip" },
      }),
    );
    expect(successSpy).toHaveBeenCalled();
  });

  it("supports Wait, Join, and Force with reason", async () => {
    const acceptTriage = vi.fn<CodeDenClient["automations"]["acceptTriage"]>(
      async (_itemId, req): Promise<TriageDecisionResponse> => {
        if (!req?.conflict) {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "conflict", existing: [EXISTING_WORK] },
          };
        }
        if (req.conflict.resolution === "wait") {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "queued", sessionId: "s-queued-55", behind: ["s-active-55"] },
          };
        }
        if (req.conflict.resolution === "join") {
          return {
            item: { ...TRIAGE_ITEM, status: "resolved" },
            start: { status: "joined", sessionId: "s-active-55" },
          };
        }
        return {
          item: { ...TRIAGE_ITEM, status: "resolved" },
          start: { status: "started", sessionId: "s-forced-55" },
        };
      },
    );

    const firstRender = await renderTriageCard(acceptTriage);
    fireEvent.click(screen.getByRole("button", { name: /Take it on/ }));
    await screen.findByTestId("triage-conflict-panel");
    fireEvent.click(screen.getByRole("button", { name: "Wait" }));
    await waitFor(() =>
      expect(acceptTriage).toHaveBeenCalledWith(TRIAGE_ITEM.id, {
        conflict: { resolution: "wait", behindId: "s-active-55" },
      }),
    );
    firstRender.unmount();

    const secondRender = await renderTriageCard(acceptTriage);
    fireEvent.click(screen.getByRole("button", { name: /Take it on/ }));
    await screen.findByTestId("triage-conflict-panel");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await waitFor(() =>
      expect(acceptTriage).toHaveBeenCalledWith(TRIAGE_ITEM.id, {
        conflict: { resolution: "join", sessionId: "s-active-55" },
      }),
    );
    secondRender.unmount();

    await renderTriageCard(acceptTriage);
    fireEvent.click(screen.getByRole("button", { name: /Take it on/ }));
    await screen.findByTestId("triage-conflict-panel");

    fireEvent.click(screen.getByRole("button", { name: "Force" }));
    fireEvent.change(screen.getByLabelText("Reason to start anyway"), {
      target: { value: "Urgent hotfix" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Start anyway" }));

    await waitFor(() =>
      expect(acceptTriage).toHaveBeenCalledWith(TRIAGE_ITEM.id, {
        conflict: { resolution: "force", reason: "Urgent hotfix" },
      }),
    );
  });

  it("navigates to the matching session when clicking Open session", async () => {
    const acceptTriage = vi.fn<CodeDenClient["automations"]["acceptTriage"]>(
      async (): Promise<TriageDecisionResponse> => ({
        item: { ...TRIAGE_ITEM, status: "resolved" },
        start: { status: "conflict", existing: [EXISTING_WORK] },
      }),
    );

    await renderTriageCard(acceptTriage);
    fireEvent.click(screen.getByRole("button", { name: /Take it on/ }));
    await screen.findByTestId("triage-conflict-panel");

    fireEvent.click(screen.getByRole("button", { name: "Open session" }));
    expect((await screen.findByTestId("opened-session")).textContent).toBe("s-active-55");
  });

  it("normalizes Rust single-session conflict and queued responses to contract shape", () => {
    const rawConflict = {
      item: TRIAGE_ITEM,
      start: {
        status: "conflict",
        existing: {
          id: "s-rust-55",
          projectId: "p-storefront",
          title: "#55 Race condition",
          workKey: "issue:55",
          status: "waiting",
          createdAt: "2026-12-01T00:00:00.000Z",
        },
      },
    };
    const normalized = normalizeTriageDecisionResponse(rawConflict) as TriageDecisionResponse;
    expect(normalized.start?.status).toBe("conflict");
    if (normalized.start?.status === "conflict") {
      expect(normalized.start.existing).toHaveLength(1);
      expect(normalized.start.existing[0]?.sessionId).toBe("s-rust-55");
      expect(normalized.start.existing[0]?.purpose).toBe("#55 Race condition");
    }

    const rawQueued = {
      item: TRIAGE_ITEM,
      start: {
        status: "queued",
        sessionId: "s-rust-q",
      },
    };
    const normalizedQueued = normalizeTriageDecisionResponse(rawQueued) as TriageDecisionResponse;
    expect(normalizedQueued.start).toEqual({
      status: "queued",
      sessionId: "s-rust-q",
      behind: [],
    });

    const rawSparseConflict = {
      item: TRIAGE_ITEM,
      start: {
        status: "conflict",
        existing: {
          id: "",
          title: "Fallback title",
        },
      },
    };
    const normalizedSparse = normalizeTriageDecisionResponse(
      rawSparseConflict,
    ) as TriageDecisionResponse;
    expect(normalizedSparse.start?.status).toBe("conflict");
    if (normalizedSparse.start?.status === "conflict") {
      expect(normalizedSparse.start.existing[0]?.workKey).toBe("session:unknown");
      expect(normalizedSparse.start.existing[0]?.startedAt).toBe(TRIAGE_ITEM.updatedAt);
    }
  });

  it("keeps inline conflict controls interactive after remount with already_running resolution", async () => {
    const remountedItem: InboxItem = {
      ...TRIAGE_ITEM,
      status: "resolved",
      resolution: {
        by: "codeden",
        decision: "already_running",
        summary: "Already being worked on: #55 Race condition",
        existingSessionId: "s-active-55",
        workKey: "issue:55",
      },
    };
    const acceptTriage = vi.fn<CodeDenClient["automations"]["acceptTriage"]>(
      async (): Promise<TriageDecisionResponse> => ({
        item: {
          ...TRIAGE_ITEM,
          status: "resolved",
          resolution: { decision: "join", sessionId: "s-active-55" },
        },
        start: { status: "joined", sessionId: "s-active-55" },
      }),
    );

    await renderTriageCard(acceptTriage, remountedItem);

    const conflictPanel = screen.getByTestId("triage-conflict-panel");
    expect(conflictPanel.textContent).toContain("Already being worked on: #55 Race condition");
    expect(screen.getByRole("button", { name: "Open session" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Wait" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Join" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Skip" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Force" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await waitFor(() =>
      expect(acceptTriage).toHaveBeenCalledWith(TRIAGE_ITEM.id, {
        conflict: { resolution: "join", sessionId: "s-active-55" },
      }),
    );
  });
});
