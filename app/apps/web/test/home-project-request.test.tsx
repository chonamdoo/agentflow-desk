import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RoleChat } from "@/components/orchestration/role-chat";
import {
  HomeProjectRequestCard,
  homeProjectAmbiguityMessage,
  parseHomeProjectDirective,
} from "@/components/ui/design-system";
import type {
  ConfirmHomeProjectRequestInput,
  HomeProjectRequestInput,
  HomeProjectRequestResult,
} from "@/lib/api/feature-apis";
import { createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("httpOrchestrationApi home project request", () => {
  it("posts direct project request and parses delivered response", async () => {
    const calls: { url: string; method: string; body: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        calls.push({
          url,
          method: init.method ?? "GET",
          body: init.body ? JSON.parse(String(init.body)) : undefined,
        });
        return new Response(
          JSON.stringify({
            kind: "delivered",
            bindingId: "hb-1",
            homeMessageId: "hm-1",
            projectId: "proj-alpha",
            sessionId: "sess-pm-alpha",
            wake: { provenance: "user", turnIndex: 1, mayStartSessions: true },
            turn: { status: "sent" },
          }),
          { status: 200 },
        );
      }),
    );

    const api = httpOrchestrationApi(createFetcher("http://127.0.0.1:4321", () => {}));
    const result = await api.sendHomeProjectRequest({
      content: "Ship the login fix",
      targetProjectId: "proj-alpha",
      targetEpoch: "2026-12-08T00:00:00Z",
      requestId: "req-1",
    });

    expect(calls).toEqual([
      {
        url: "http://127.0.0.1:4321/api/orchestration/home/project-request",
        method: "POST",
        body: {
          content: "Ship the login fix",
          targetProjectId: "proj-alpha",
          targetEpoch: "2026-12-08T00:00:00Z",
          requestId: "req-1",
        },
      },
    ]);
    expect(result).toEqual({
      kind: "delivered",
      bindingId: "hb-1",
      homeMessageId: "hm-1",
      projectId: "proj-alpha",
      sessionId: "sess-pm-alpha",
      wake: { provenance: "user", turnIndex: 1, mayStartSessions: true },
      turn: { status: "sent" },
    });
  });

  it("parses ambiguous_project_target response and confirms selected candidate", async () => {
    const calls: { url: string; method: string; body: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        calls.push({
          url,
          method: init.method ?? "GET",
          body: init.body ? JSON.parse(String(init.body)) : undefined,
        });
        if (url.endsWith("/confirm")) {
          return new Response(
            JSON.stringify({
              kind: "delivered",
              bindingId: "hb-ambig",
              homeMessageId: "hm-ambig",
              projectId: "p-dup-a",
              sessionId: "sess-pm-dup-a",
            }),
            { status: 200 },
          );
        }
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-ambig",
            homeMessageId: "hm-ambig",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-dup-a", name: "Dup Alpha", targetEpoch: "ep-a" },
              { projectId: "p-dup-b", projectName: "Dup Beta", targetEpoch: "ep-b" },
            ],
            wakes: 0,
          }),
          { status: 200 },
        );
      }),
    );

    const api = httpOrchestrationApi(createFetcher("http://127.0.0.1:4321", () => {}));
    const ambig = await api.sendHomeProjectRequest({
      content: "Fix flaky test",
      projectName: "dup",
    });

    expect(ambig).toEqual({
      kind: "ambiguous_project_target",
      bindingId: "hb-ambig",
      homeMessageId: "hm-ambig",
      reason: "multiple_matches",
      candidates: [
        { projectId: "p-dup-a", projectName: "Dup Alpha", targetEpoch: "ep-a" },
        { projectId: "p-dup-b", projectName: "Dup Beta", targetEpoch: "ep-b" },
      ],
      wakes: 0,
    });

    const confirmed = await api.confirmHomeProjectRequest("hb-ambig", {
      content: "Fix flaky test",
      targetProjectId: "p-dup-a",
      targetEpoch: "ep-a",
    });
    expect(confirmed.kind).toBe("delivered");
    expect(calls[1]).toEqual({
      url: "http://127.0.0.1:4321/api/orchestration/home/project-request/hb-ambig/confirm",
      method: "POST",
      body: {
        content: "Fix flaky test",
        targetProjectId: "p-dup-a",
        targetEpoch: "ep-a",
      },
    });
  });

  it("rejects empty content, missing target, and unsafe bindingId before hitting fetch", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    const api = httpOrchestrationApi(createFetcher("http://127.0.0.1:4321", () => {}));

    await expect(
      api.sendHomeProjectRequest({ content: "   ", targetProjectId: "p1" }),
    ).rejects.toThrow("Message content is required");
    await expect(api.sendHomeProjectRequest({ content: "hi" })).rejects.toThrow(
      "targetProjectId or projectName is required",
    );
    await expect(
      api.confirmHomeProjectRequest("../escape", {
        targetProjectId: "p1",
        targetEpoch: "ep-1",
      }),
    ).rejects.toThrow("Invalid bindingId");
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});

describe("Home project request directive and ambiguity labels", () => {
  it("parses /pm and /project directives including quoted project names", () => {
    expect(parseHomeProjectDirective("/pm storefront Ship the fix")).toEqual({
      projectName: "storefront",
      content: "Ship the fix",
    });
    expect(parseHomeProjectDirective('/project "My Core App" Check CI logs')).toEqual({
      projectName: "My Core App",
      content: "Check CI logs",
    });
    expect(parseHomeProjectDirective("/pm storefront")).toBeNull();
    expect(parseHomeProjectDirective("regular home message")).toBeNull();
  });

  it("formats ambiguity reasons in plain Korean without leaking raw protocol codes", () => {
    for (const reason of ["multiple_matches", "released_name", "no_match"]) {
      const label = homeProjectAmbiguityMessage(reason);
      expect(label).not.toContain(reason);
      expect(label.length).toBeGreaterThan(10);
    }
  });
});

describe("HomeProjectRequestCard and RoleChat Home wiring", () => {
  it("guards candidate confirmation against rapid double-click", async () => {
    const deferred = Promise.withResolvers<void>();
    const onConfirm = vi.fn(() => deferred.promise);
    const onDismiss = vi.fn();

    renderWithClient(
      <HomeProjectRequestCard
        state={{
          phase: "ambiguous",
          bindingId: "hb-1",
          reason: "multiple_matches",
          content: "Fix flaky test",
          candidates: [
            { projectId: "p-a", projectName: "Alpha", targetEpoch: "ep-a" },
            { projectId: "p-b", projectName: "Beta", targetEpoch: "ep-b" },
          ],
          error: null,
        }}
        onConfirmCandidate={onConfirm}
        onDismiss={onDismiss}
      />,
    );

    const alphaBtn = screen.getByTestId("home-project-candidate-p-a") as HTMLButtonElement;
    const betaBtn = screen.getByTestId("home-project-candidate-p-b") as HTMLButtonElement;

    fireEvent.click(alphaBtn);
    fireEvent.click(alphaBtn);
    fireEvent.click(betaBtn);

    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(onConfirm).toHaveBeenCalledWith({
      projectId: "p-a",
      projectName: "Alpha",
      targetEpoch: "ep-a",
    });
    expect(alphaBtn.disabled).toBe(true);
    expect(betaBtn.disabled).toBe(true);

    deferred.resolve();
    await waitFor(() => expect(alphaBtn.disabled).toBe(false));
  });

  it("routes targeted Home request directly to PM and resolves ambiguity inline without leaving Home", async () => {
    const baseClient = createMockClient();
    const initialPath = window.location.pathname;
    const sendOrchestratorSpy = vi.fn();
    const confirmDeferred = Promise.withResolvers<HomeProjectRequestResult>();
    const sendHomeProjectRequest = vi.fn(
      async (req: HomeProjectRequestInput): Promise<HomeProjectRequestResult> => {
        if (req.projectName === "dup") {
          return {
            kind: "ambiguous_project_target",
            bindingId: "hb-dup-1",
            homeMessageId: "hm-dup-1",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-storefront", projectName: "Storefront", targetEpoch: "ep-store" },
              { projectId: "p-billing", projectName: "Billing", targetEpoch: "ep-bill" },
            ],
            wakes: 0,
          };
        }
        return {
          kind: "delivered",
          bindingId: "hb-direct-1",
          homeMessageId: "hm-direct-1",
          projectId: req.targetProjectId ?? "p-storefront",
          sessionId: "sess-pm-storefront",
        };
      },
    );
    const confirmHomeProjectRequest = vi.fn(
      (_bindingId: string, _req: ConfirmHomeProjectRequestInput) => confirmDeferred.promise,
    );

    const client = {
      ...baseClient,
      getSnapshot: async () => {
        const s = await baseClient.getSnapshot();
        return {
          ...s,
          sessions: s.sessions.filter((x) => x.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
      orchestration: {
        ...baseClient.orchestration,
        send: sendOrchestratorSpy,
        sendHomeProjectRequest,
        confirmHomeProjectRequest,
      },
    };

    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "p-storefront" } });

    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "Ship checkout patch" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    expect(sendOrchestratorSpy).not.toHaveBeenCalled();
    expect(sendHomeProjectRequest.mock.calls[0]?.[0]).toMatchObject({
      content: "Ship checkout patch",
      targetProjectId: "p-storefront",
    });
    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
    expect(window.location.pathname).toBe(initialPath);

    fireEvent.click(screen.getByTestId("home-project-target-clear"));
    fireEvent.change(box, { target: { value: "/pm dup Fix flaky test" } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(await screen.findByTestId("home-project-ambiguity-card")).toBeTruthy();
    expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2);
    expect(sendHomeProjectRequest.mock.calls[1]?.[0]).toMatchObject({
      content: "Fix flaky test",
      projectName: "dup",
    });

    const candidateBtn = screen.getByTestId("home-project-candidate-p-storefront");
    fireEvent.click(candidateBtn);
    fireEvent.click(candidateBtn);
    expect(confirmHomeProjectRequest).toHaveBeenCalledTimes(1);
    expect(confirmHomeProjectRequest).toHaveBeenCalledWith("hb-dup-1", {
      content: "Fix flaky test",
      targetProjectId: "p-storefront",
      targetEpoch: "ep-store",
    });

    confirmDeferred.resolve({
      kind: "delivered",
      bindingId: "hb-dup-1",
      homeMessageId: "hm-dup-1",
      projectId: "p-storefront",
      sessionId: "sess-pm-storefront",
    });

    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
    expect(screen.queryByTestId("home-project-ambiguity-card")).toBeNull();
    expect(window.location.pathname).toBe(initialPath);
  });

  it("shows inline error when confirmation fails and allows retrying another candidate", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi.fn(
      async (): Promise<HomeProjectRequestResult> => ({
        kind: "ambiguous_project_target",
        bindingId: "hb-retry-1",
        homeMessageId: "hm-retry-1",
        reason: "no_match",
        candidates: [
          { projectId: "p-storefront", projectName: "Storefront", targetEpoch: "ep-store" },
          { projectId: "p-billing", projectName: "Billing", targetEpoch: "ep-bill" },
        ],
        wakes: 0,
      }),
    );
    const confirmHomeProjectRequest = vi
      .fn<
        (
          bindingId: string,
          req: ConfirmHomeProjectRequestInput,
        ) => Promise<HomeProjectRequestResult>
      >()
      .mockRejectedValueOnce(new Error("target_epoch_mismatch"))
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "hb-retry-1",
        homeMessageId: "hm-retry-1",
        projectId: "p-billing",
        sessionId: "sess-pm-billing",
      });

    const client = {
      ...baseClient,
      getSnapshot: async () => {
        const s = await baseClient.getSnapshot();
        return {
          ...s,
          sessions: s.sessions.filter((x) => x.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
      orchestration: {
        ...baseClient.orchestration,
        sendHomeProjectRequest,
        confirmHomeProjectRequest,
      },
    };

    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/project unknown Check status" } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(await screen.findByTestId("home-project-ambiguity-card")).toBeTruthy();
    fireEvent.click(screen.getByTestId("home-project-candidate-p-storefront"));

    const alert = await screen.findByTestId("home-project-ambiguity-error");
    expect(alert.textContent).toContain("프로젝트 상태가 바뀌어");
    expect(alert.textContent).not.toContain("target_epoch_mismatch");

    const billingBtn = screen.getByTestId("home-project-candidate-p-billing") as HTMLButtonElement;
    expect(billingBtn.disabled).toBe(false);
    fireEvent.click(billingBtn);

    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
    expect(confirmHomeProjectRequest).toHaveBeenCalledTimes(2);
  });
});
