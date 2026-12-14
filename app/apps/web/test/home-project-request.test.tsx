import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  formatHomeProjectRequestError,
  HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE,
  useHomeProjectRequestController,
} from "@/components/orchestration/home-project-request-controller";
import { RoleChat, roleDraftKey } from "@/components/orchestration/role-chat";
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
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
});

function StaleConfirmHarness() {
  const ctrl = useHomeProjectRequestController(roleDraftKey("orchestrator", null));
  return (
    <div>
      <span data-testid="phase">
        {ctrl.state.phase === "ambiguous" ? ctrl.state.bindingId : ctrl.state.phase}
      </span>
      <button
        type="button"
        data-testid="send-a"
        onClick={() => void ctrl.sendTargeted({ text: "/pm dup Request A", attachments: [] })}
      />
      <button
        type="button"
        data-testid="confirm-a"
        onClick={() =>
          void ctrl.confirmCandidate({
            projectId: "p-a",
            projectName: "Alpha",
            targetEpoch: "ep-a",
          })
        }
      />
      <button
        type="button"
        data-testid="send-b"
        onClick={() => void ctrl.sendTargeted({ text: "/pm other Request B", attachments: [] })}
      />
    </div>
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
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
        content: "hi",
        targetProjectId: "p1",
        targetEpoch: "ep-1",
      }),
    ).rejects.toThrow("Invalid bindingId");
    await expect(
      api.confirmHomeProjectRequest("hb-1", {
        content: "   ",
        targetProjectId: "p1",
        targetEpoch: "ep-1",
      }),
    ).rejects.toThrow("Message content is required");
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

  it("formats ambiguity reasons and WP-S2 error codes in plain Korean without leaking raw codes", () => {
    for (const reason of ["multiple_matches", "released_name", "no_match"]) {
      const label = homeProjectAmbiguityMessage(reason);
      expect(label).not.toContain(reason);
      expect(label.length).toBeGreaterThan(10);
    }
    for (const code of [
      "estop_active",
      "target_epoch_mismatch",
      "binding_already_consumed",
      "binding_not_pending",
      "binding_not_found",
      "request_id_reused",
      "home_message_already_bound",
      "raw_sha256_mismatch",
      "target_not_candidate",
      "target_required",
      "turn_budget_exhausted",
      "project_not_found",
    ]) {
      const label = formatHomeProjectRequestError(new Error(code));
      expect(label).not.toContain(code);
      expect(label.length).toBeGreaterThan(8);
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

  it("refuses targeted Home send with attachments and preserves draft text and files", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi.fn();
    const sendOrchestrator = vi.fn();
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
        send: sendOrchestrator,
        sendHomeProjectRequest,
      },
    };

    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "p-storefront" } });

    const key = roleDraftKey("orchestrator", null);
    act(() => {
      useComposerStore.getState().setText(key, "Inspect attached screenshot");
      useComposerStore.getState().addAttachments(key, [
        {
          id: "att-1",
          type: "image",
          mediaType: "image/png",
          name: "shot.png",
          data: "AAAA",
          previewUrl: "data:image/png;base64,AAAA",
        },
      ]);
    });

    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.keyDown(box, { key: "Enter" });

    const errCard = await screen.findByTestId("home-project-request-error");
    expect(errCard.textContent).toContain(HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE);
    expect(sendHomeProjectRequest).not.toHaveBeenCalled();
    expect(sendOrchestrator).not.toHaveBeenCalled();

    const keptDraft = getDraft(useComposerStore.getState(), key);
    expect(keptDraft.text).toBe("Inspect attached screenshot");
    expect(keptDraft.attachments).toHaveLength(1);
  });

  it("keeps the chosen project with the draft across navigation and rejects a reused id", async () => {
    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    const sendHomeProjectRequest = vi.fn(base.orchestration.sendHomeProjectRequest);
    const client = {
      ...base,
      orchestration: { ...base.orchestration, send, sendHomeProjectRequest },
      getSnapshot: async () => {
        const snapshot = await base.getSnapshot();
        return {
          ...snapshot,
          sessions: snapshot.sessions.filter((item) => item.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };
    const view = <RoleChat kind="orchestrator" projectId={null} empty={() => null} />;
    const first = renderWithClient(view, client);
    const picker = await screen.findByTestId("home-project-target-select");
    fireEvent.change(picker, { target: { value: "p-storefront" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
      target: { value: "Check this release" },
    });
    first.unmount();
    renderWithClient(view, {
      ...client,
      getSnapshot: async () => {
        const snapshot = await client.getSnapshot();
        return {
          ...snapshot,
          projects: snapshot.projects.map((item) =>
            item.id === "p-storefront" ? { ...item, createdAt: "2026-12-13T00:00:00Z" } : item,
          ),
        };
      },
    });
    const input = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect((await screen.findByTestId("home-project-request-error")).textContent).toContain(
      "대상을 다시 선택",
    );
    expect(send).not.toHaveBeenCalled();
    expect(sendHomeProjectRequest).not.toHaveBeenCalled();
    expect((input as HTMLTextAreaElement).value).toBe("Check this release");
  });

  it("disables project target selector while confirm is in flight and re-enables for subsequent requests", async () => {
    const baseClient = createMockClient();
    const confirmDeferred = Promise.withResolvers<HomeProjectRequestResult>();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockResolvedValueOnce({
        kind: "ambiguous_project_target",
        bindingId: "hb-card-a",
        homeMessageId: "hm-card-a",
        reason: "multiple_matches",
        candidates: [
          { projectId: "p-storefront", projectName: "Storefront", targetEpoch: "ep-store" },
        ],
        wakes: 0,
      })
      .mockResolvedValueOnce({
        kind: "ambiguous_project_target",
        bindingId: "hb-card-b",
        homeMessageId: "hm-card-b",
        reason: "no_match",
        candidates: [{ projectId: "p-billing", projectName: "Billing", targetEpoch: "ep-bill" }],
        wakes: 0,
      });
    const confirmHomeProjectRequest = vi.fn(() => confirmDeferred.promise);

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

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm dup Card A request" } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(await screen.findByTestId("home-project-ambiguity-card")).toBeTruthy();
    fireEvent.click(screen.getByTestId("home-project-candidate-p-storefront"));
    expect(confirmHomeProjectRequest).toHaveBeenCalledTimes(1);

    expect(select.disabled).toBe(true);

    confirmDeferred.resolve({
      kind: "delivered",
      bindingId: "hb-card-a",
      homeMessageId: "hm-card-a",
      projectId: "p-storefront",
      sessionId: "sess-pm-storefront",
    });

    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
    expect(select.disabled).toBe(false);

    fireEvent.change(box, { target: { value: "/pm unknown Card B request" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByTestId("home-project-candidate-p-billing")).toBeTruthy();
  });

  it("intercepts project-targeted requests in SessionComposer when orchestrator session exists", async () => {
    const baseClient = createMockClient();
    const snapshot = await baseClient.getSnapshot();
    const orchSession = snapshot.sessions.find((s) => s.role === "orchestrator" && !s.archivedAt);
    expect(orchSession).toBeTruthy();

    const sendMessageSpy = vi.fn(baseClient.sendMessage);
    const sendHomeProjectRequest = vi.fn(
      async (req: HomeProjectRequestInput): Promise<HomeProjectRequestResult> => ({
        kind: "delivered",
        bindingId: "hb-active-1",
        homeMessageId: "hm-active-1",
        projectId: req.targetProjectId ?? "p-storefront",
        sessionId: "sess-pm-storefront",
      }),
    );

    const client = {
      ...baseClient,
      sendMessage: sendMessageSpy,
      orchestration: {
        ...baseClient.orchestration,
        sendHomeProjectRequest,
      },
    };

    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client, {
      withRouter: true,
    });

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "p-storefront" } });

    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Run release check" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    expect(sendMessageSpy).not.toHaveBeenCalled();
    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
  });

  it("enforces one-time CAS, candidate, and epoch checks in mock orchestration client", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const activeProject = snapshot.projects.find((p) => !p.archivedAt);
    if (!activeProject) {
      throw new Error("expected at least one active mock project");
    }

    const ambig = await client.orchestration.sendHomeProjectRequest({
      content: "Check mock CAS",
      projectName: "nonexistent-project",
    });
    expect(ambig.kind).toBe("ambiguous_project_target");
    if (ambig.kind !== "ambiguous_project_target") return;

    await expect(
      client.orchestration.confirmHomeProjectRequest(ambig.bindingId, {
        content: "Tampered text",
        targetProjectId: activeProject.id,
        targetEpoch: activeProject.createdAt,
      }),
    ).rejects.toThrow("raw_sha256_mismatch");

    await expect(
      client.orchestration.confirmHomeProjectRequest(ambig.bindingId, {
        content: "Check mock CAS",
        targetProjectId: activeProject.id,
        targetEpoch: "wrong-epoch",
      }),
    ).rejects.toThrow("target_epoch_mismatch");

    const delivered = await client.orchestration.confirmHomeProjectRequest(ambig.bindingId, {
      content: "Check mock CAS",
      targetProjectId: activeProject.id,
      targetEpoch: activeProject.createdAt,
    });
    expect(delivered.kind).toBe("delivered");

    await expect(
      client.orchestration.confirmHomeProjectRequest(ambig.bindingId, {
        content: "Check mock CAS",
        targetProjectId: activeProject.id,
        targetEpoch: activeProject.createdAt,
      }),
    ).rejects.toThrow("binding_not_pending");
  });

  it("ignores late confirmCandidate resolution when bindingId no longer matches active state", async () => {
    const baseClient = createMockClient();
    const confirmDeferred = Promise.withResolvers<HomeProjectRequestResult>();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockResolvedValueOnce({
        kind: "ambiguous_project_target",
        bindingId: "hb-old",
        homeMessageId: "hm-old",
        reason: "multiple_matches",
        candidates: [{ projectId: "p-a", projectName: "Alpha", targetEpoch: "ep-a" }],
        wakes: 0,
      })
      .mockResolvedValueOnce({
        kind: "ambiguous_project_target",
        bindingId: "hb-new",
        homeMessageId: "hm-new",
        reason: "no_match",
        candidates: [{ projectId: "p-b", projectName: "Beta", targetEpoch: "ep-b" }],
        wakes: 0,
      });
    const confirmHomeProjectRequest = vi.fn(() => confirmDeferred.promise);
    const client = {
      ...baseClient,
      orchestration: {
        ...baseClient.orchestration,
        sendHomeProjectRequest,
        confirmHomeProjectRequest,
      },
    };

    renderWithClient(<StaleConfirmHarness />, client);
    fireEvent.click(screen.getByTestId("send-a"));
    await waitFor(() => expect(screen.getByTestId("phase").textContent).toBe("hb-old"));

    fireEvent.click(screen.getByTestId("confirm-a"));
    expect(confirmHomeProjectRequest).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("send-b"));
    await waitFor(() => expect(screen.getByTestId("phase").textContent).toBe("hb-new"));

    await act(async () => {
      confirmDeferred.resolve({
        kind: "delivered",
        bindingId: "hb-old",
        homeMessageId: "hm-old",
        projectId: "p-a",
        sessionId: "sess-old",
      });
      await confirmDeferred.promise;
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId("phase").textContent).toBe("hb-new");
  });

  it("isolates identical questions across two projects, renders provenance and clickable evidence links, and preserves in-flight target across picker switch (#831)", async () => {
    const baseClient = createMockClient();
    const firstDeferred = Promise.withResolvers<HomeProjectRequestResult>();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockImplementationOnce(() => firstDeferred.promise)
      .mockImplementationOnce(async (req) => ({
        kind: "delivered",
        bindingId: "hb-billing-2",
        homeMessageId: "hm-billing-2",
        projectId: req.targetProjectId ?? "p-billing",
        sessionId: "sess-pm-billing-2",
        wake: { provenance: "user", role: "pm", projectId: "p-billing" },
      }));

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
      },
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    const box = screen.getByRole("textbox", { name: "Message" });
    const sameQuestion = "현재 상태 브리핑해줘";
    fireEvent.change(select, { target: { value: "p-storefront" } });
    fireEvent.change(box, { target: { value: sameQuestion } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    expect(sendHomeProjectRequest.mock.calls[0]?.[0]).toMatchObject({
      targetProjectId: "p-storefront",
      content: sameQuestion,
    });

    fireEvent.change(select, { target: { value: "p-billing" } });
    firstDeferred.resolve({
      kind: "delivered",
      bindingId: "hb-storefront-1",
      homeMessageId: "hm-storefront-1",
      projectId: "p-storefront",
      sessionId: "sess-pm-storefront-1",
      wake: { provenance: "user", role: "pm", projectId: "p-storefront" },
    });

    const deliveredA = await screen.findByTestId("home-project-request-delivered");
    expect(deliveredA.getAttribute("data-project-id")).toBe("p-storefront");
    expect(deliveredA.getAttribute("data-session-id")).toBe("sess-pm-storefront-1");
    expect(deliveredA.getAttribute("data-provenance")).toBe("user");
    expect(screen.getByTestId("home-project-delivered-provenance").textContent).toContain(
      "사용자 (홈 직접 요청)",
    );
    const linkA = screen.getByTestId("home-project-evidence-link") as HTMLAnchorElement;
    expect(linkA.getAttribute("href")).toBe("/sessions/sess-pm-storefront-1");
    expect(
      (screen.getByTestId("home-project-delivered-project") as HTMLAnchorElement).getAttribute(
        "href",
      ),
    ).toBe("/projects/p-storefront/pm");

    fireEvent.change(box, { target: { value: sameQuestion } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2));
    expect(sendHomeProjectRequest.mock.calls[1]?.[0]).toMatchObject({
      targetProjectId: "p-billing",
      content: sameQuestion,
    });
    expect(sendHomeProjectRequest.mock.calls[1]?.[0]?.requestId).not.toBe(
      sendHomeProjectRequest.mock.calls[0]?.[0]?.requestId,
    );

    await waitFor(() => {
      expect(
        screen.getByTestId("home-project-request-delivered").getAttribute("data-project-id"),
      ).toBe("p-billing");
    });
    const linkB = screen.getByTestId("home-project-evidence-link") as HTMLAnchorElement;
    expect(linkB.getAttribute("href")).toBe("/sessions/sess-pm-billing-2");
  });

  it("shows unknown provenance without faking user when server omits wake.provenance (#831)", () => {
    renderWithClient(
      <HomeProjectRequestCard
        state={{
          phase: "delivered",
          bindingId: "hb-no-prov",
          projectId: "p-a",
          projectName: "Alpha",
          sessionId: "sess-a",
          provenance: null,
          content: "Check status",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );

    expect(
      screen.getByTestId("home-project-delivered-provenance").getAttribute("data-provenance"),
    ).toBe("unknown");
    expect(screen.getByTestId("home-project-delivered-provenance").textContent).toContain("미확인");
  });

  it("records failedAt timestamp, blocks offline/readonly/403/401 with zero side effects, and reuses requestId on transient retry (#831)", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockRejectedValueOnce(new ApiRequestError(503, "server_unavailable", "Temporary outage"))
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "hb-retry-1",
        homeMessageId: "hm-retry-1",
        projectId: "p-storefront",
        sessionId: "sess-pm-retry-1",
        wake: { provenance: "user" },
      })
      .mockRejectedValueOnce(new ApiRequestError(403, "forbidden", "Read-only session"));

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
      },
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(select, { target: { value: "p-storefront" } });

    useConnectionStore.setState({ disconnected: true });
    fireEvent.change(box, { target: { value: "오프라인 테스트" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const offlineErr = await screen.findByTestId("home-project-request-error");
    expect(offlineErr.getAttribute("data-error-code")).toBe("offline");
    expect(screen.getByTestId("home-project-error-time").getAttribute("datetime")).toMatch(
      /^\d{4}-\d{2}-\d{2}T/,
    );
    expect(sendHomeProjectRequest).toHaveBeenCalledTimes(0);
    expect(getDraft(useComposerStore.getState(), roleDraftKey("orchestrator", null)).text).toBe(
      "오프라인 테스트",
    );

    useConnectionStore.setState({ disconnected: false });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    const transientErr = await screen.findByTestId("home-project-request-error");
    expect(transientErr.getAttribute("data-error-code")).toBe("server_unavailable");
    expect(screen.getByTestId("home-project-error-time").getAttribute("datetime")).toMatch(
      /^\d{4}-\d{2}-\d{2}T/,
    );
    const firstReqId = sendHomeProjectRequest.mock.calls[0]?.[0]?.requestId;
    const firstHomeMsgId = sendHomeProjectRequest.mock.calls[0]?.[0]?.homeMessageId;
    expect(firstReqId).toBeTruthy();
    expect(firstHomeMsgId).toBeTruthy();

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2));
    expect(sendHomeProjectRequest.mock.calls[1]?.[0]?.requestId).toBe(firstReqId);
    expect(sendHomeProjectRequest.mock.calls[1]?.[0]?.homeMessageId).toBe(firstHomeMsgId);
    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();

    fireEvent.change(box, { target: { value: "읽기 전용 테스트" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(3));
    const readonlyErr = await screen.findByTestId("home-project-request-error");
    expect(readonlyErr.getAttribute("data-error-code")).toBe("forbidden");
    expect(readonlyErr.textContent).toContain("읽기 전용 권한");
    expect(screen.getByTestId("home-project-error-time")).toBeTruthy();

    fireEvent.keyDown(box, { key: "Enter" });
    expect(sendHomeProjectRequest).toHaveBeenCalledTimes(3);
  });

  it("blocks confirmCandidate offline with timestamp and zero side effects (#831)", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi.fn(
      async (): Promise<HomeProjectRequestResult> => ({
        kind: "ambiguous_project_target",
        bindingId: "hb-off-ambig",
        homeMessageId: "hm-off-ambig",
        reason: "multiple_matches",
        candidates: [
          { projectId: "p-storefront", projectName: "Storefront", targetEpoch: "ep-1" },
          { projectId: "p-billing", projectName: "Billing", targetEpoch: "ep-2" },
        ],
        wakes: 0,
      }),
    );
    const confirmHomeProjectRequest = vi.fn(
      async (): Promise<HomeProjectRequestResult> => ({
        kind: "delivered",
        bindingId: "hb-off-ambig",
        homeMessageId: "hm-off-ambig",
        projectId: "p-storefront",
        sessionId: "sess-pm-1",
      }),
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
        sendHomeProjectRequest,
        confirmHomeProjectRequest,
      },
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm dup 상태 확인" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByTestId("home-project-ambiguity-card")).toBeTruthy();

    useConnectionStore.setState({ disconnected: true });
    fireEvent.click(screen.getByTestId("home-project-candidate-p-storefront"));

    const err = await screen.findByTestId("home-project-ambiguity-error");
    expect(err.textContent?.toLowerCase()).toMatch(/offline|오프라인/);
    expect(
      screen.getByTestId("home-project-ambiguity-error-time").getAttribute("datetime"),
    ).toMatch(/^\d{4}-\d{2}-\d{2}T/);
    expect(confirmHomeProjectRequest).not.toHaveBeenCalled();
  });

  it("does not latch readOnlyDenied on 403 estop_active, protected_path, or forbidden_origin and allows subsequent retry (#831)", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockRejectedValueOnce(new ApiRequestError(403, "estop_active", "Emergency stop is active"))
      .mockRejectedValueOnce(
        new ApiRequestError(403, "protected_path", "Path is protected by policy"),
      )
      .mockRejectedValueOnce(new ApiRequestError(403, "forbidden_origin", "Origin rejected"))
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "hb-after-estop",
        homeMessageId: "hm-after-estop",
        projectId: "p-storefront",
        sessionId: "sess-pm-after-estop",
        wake: { provenance: "user" },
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
      },
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(select, { target: { value: "p-storefront" } });
    fireEvent.change(box, { target: { value: "정지 해제 후 실행 요청" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    const estopErr = await screen.findByTestId("home-project-request-error");
    expect(estopErr.getAttribute("data-error-code")).toBe("estop_active");
    expect(estopErr.textContent).toContain("전체 정지가 켜져 있어");
    expect(estopErr.textContent).not.toContain("읽기 전용 권한");

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2));
    const protectedErr = await screen.findByTestId("home-project-request-error");
    expect(protectedErr.getAttribute("data-error-code")).toBe("protected_path");
    expect(protectedErr.textContent).toContain("보호된 경로 정책");

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(3));
    const originErr = await screen.findByTestId("home-project-request-error");
    expect(originErr.getAttribute("data-error-code")).toBe("forbidden_origin");
    expect(originErr.textContent).toContain("허용되지 않은 출처");

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(4));
    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
  });

  it("handles 401 unauthorized with failedAt without latching readOnlyDenied (#831)", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockRejectedValueOnce(new ApiRequestError(401, "unauthorized", "Session token revoked"))
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "hb-after-auth",
        homeMessageId: "hm-after-auth",
        projectId: "p-storefront",
        sessionId: "sess-pm-after-auth",
        wake: { provenance: "user" },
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
      },
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(select, { target: { value: "p-storefront" } });
    fireEvent.change(box, { target: { value: "인증 만료 확인" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    const authErr = await screen.findByTestId("home-project-request-error");
    expect(authErr.getAttribute("data-error-code")).toBe("unauthorized");
    expect(authErr.textContent).toContain("인증이 만료되거나 철회되어");
    expect(screen.getByTestId("home-project-error-time").getAttribute("datetime")).toMatch(
      /^\d{4}-\d{2}-\d{2}T/,
    );

    fireEvent.change(select, { target: { value: "p-storefront" } });
    fireEvent.change(box, { target: { value: "재인증 후 확인" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2));
    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
  });

  it("clears retry state and invalidates snapshot on 409 binding_already_consumed after idempotent retry (#831)", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockRejectedValueOnce(new ApiRequestError(503, "server_unavailable", "Temporary timeout"))
      .mockRejectedValueOnce(
        new ApiRequestError(409, "binding_already_consumed", "Binding already consumed"),
      )
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "hb-fresh",
        homeMessageId: "hm-fresh",
        projectId: "p-storefront",
        sessionId: "sess-pm-fresh",
        wake: { provenance: "user" },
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
      },
    };

    const { queryClient } = renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(select, { target: { value: "p-storefront" } });
    fireEvent.change(box, { target: { value: "멱등성 재시도 확인" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1));
    const call0 = sendHomeProjectRequest.mock.calls[0]?.[0];
    expect(call0?.requestId).toBeTruthy();
    expect(call0?.homeMessageId).toBeTruthy();

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2));
    const call1 = sendHomeProjectRequest.mock.calls[1]?.[0];
    expect(call1?.requestId).toBe(call0?.requestId);
    expect(call1?.homeMessageId).toBe(call0?.homeMessageId);

    const conflictErr = await screen.findByTestId("home-project-request-error");
    expect(conflictErr.getAttribute("data-error-code")).toBe("binding_already_consumed");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["snapshot"] });

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendHomeProjectRequest).toHaveBeenCalledTimes(3));
    const call2 = sendHomeProjectRequest.mock.calls[2]?.[0];
    expect(call2?.requestId).not.toBe(call0?.requestId);
    expect(call2?.homeMessageId).not.toBe(call0?.homeMessageId);
  });

  it("maps server WakeProvenance variants, guards dot-segment IDs, and uses SPA router navigation (#831)", async () => {
    const { rerender, unmount } = renderWithClient(
      <HomeProjectRequestCard
        state={{
          phase: "delivered",
          bindingId: "hb-prov-1",
          projectId: "p-a",
          projectName: "Alpha",
          sessionId: "sess-a",
          provenance: "transition_notice",
          content: "Transition check",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );
    expect(screen.getByTestId("home-project-delivered-provenance").textContent).toContain(
      "작업 상태 전환 알림",
    );

    rerender(
      <HomeProjectRequestCard
        state={{
          phase: "delivered",
          bindingId: "hb-prov-2",
          projectId: "..",
          projectName: "Unsafe",
          sessionId: ".",
          provenance: "relay",
          content: "Relay check",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );
    expect(screen.getByTestId("home-project-delivered-provenance").textContent).toContain(
      "홈에서 전달",
    );
    const unsafeProject = screen.getByTestId("home-project-delivered-project");
    expect(unsafeProject.tagName).toBe("SPAN");
    expect(unsafeProject.getAttribute("href")).toBeNull();
    expect(screen.queryByTestId("home-project-evidence-link")).toBeNull();
    unmount();

    renderWithClient(
      <HomeProjectRequestCard
        state={{
          phase: "delivered",
          bindingId: "hb-spa",
          projectId: "p-spa",
          projectName: "SpaProject",
          sessionId: "sess-spa",
          provenance: "system",
          content: "SPA nav check",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
      createMockClient(),
      { withRouter: true },
    );

    const spaEvidenceLink = await screen.findByTestId("home-project-evidence-link");
    expect(spaEvidenceLink.getAttribute("href")).toBe("/sessions/sess-spa");
    expect(spaEvidenceLink.textContent).toContain("담당자 대화 보기");
    const clickEvent = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    spaEvidenceLink.dispatchEvent(clickEvent);
    expect(clickEvent.defaultPrevented).toBe(true);
  });

  it("uses user-facing D-plan role labels across delivered, readonly, and locked states while keeping server values and normal home routing (#1193)", async () => {
    const { rerender, unmount } = renderWithClient(
      <HomeProjectRequestCard
        state={{
          phase: "delivered",
          bindingId: "hb-d-1",
          projectId: "p-alpha",
          projectName: "Alpha",
          sessionId: "sess-alpha",
          provenance: "orchestrator",
          content: "상태 정리해 줘",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );

    const deliveredCard = screen.getByTestId("home-project-request-delivered");
    expect(deliveredCard.getAttribute("data-provenance")).toBe("orchestrator");
    expect(deliveredCard.textContent).toContain("Alpha 프로젝트 담당자에게 요청을 전달했어요");
    expect(screen.getByTestId("home-project-delivered-project").textContent).toContain(
      "수신: Alpha 프로젝트 담당자",
    );
    expect(screen.getByTestId("home-project-delivered-provenance").textContent).toContain(
      "발신: 홈에서 전달",
    );
    expect(screen.getByTestId("home-project-evidence-link").textContent).toContain(
      "담당자 대화 보기",
    );
    expect(deliveredCard.textContent).not.toMatch(/오케스트레이터|\bPM\b/);

    rerender(
      <HomeProjectRequestCard
        state={{
          phase: "delivered",
          bindingId: "hb-d-2",
          projectId: "p-alpha",
          projectName: "Alpha",
          sessionId: "sess-alpha",
          provenance: "pm",
          content: "담당자 확인",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );
    expect(
      screen.getByTestId("home-project-delivered-provenance").getAttribute("data-provenance"),
    ).toBe("pm");
    expect(screen.getByTestId("home-project-delivered-provenance").textContent).toContain(
      "발신: 프로젝트 담당자",
    );

    rerender(
      <HomeProjectRequestCard
        state={{
          phase: "error",
          targetLabel: "Alpha",
          content: "읽기 전용 확인",
          message: "읽기 전용 권한에서는 프로젝트 담당자 요청을 보낼 수 없어요.",
          errorCode: "forbidden",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );
    const readonlyCard = screen.getByTestId("home-project-request-error");
    expect(readonlyCard.textContent).toContain("Alpha 프로젝트 담당자 요청을 전달하지 못했어요");
    expect(readonlyCard.textContent).toContain(
      "읽기 전용 권한에서는 프로젝트 담당자 요청을 보낼 수 없어요.",
    );
    expect(readonlyCard.textContent).not.toMatch(/오케스트레이터|\bPM\b/);

    rerender(
      <HomeProjectRequestCard
        state={{
          phase: "error",
          targetLabel: "프로젝트 담당자",
          content: "잠금 확인",
          message: "읽기 전용 또는 잠금 상태에서는 프로젝트 담당자 요청을 보낼 수 없어요.",
          errorCode: "host_locked",
        }}
        onConfirmCandidate={vi.fn(async () => {})}
        onDismiss={vi.fn()}
      />,
    );
    const lockedCard = screen.getByTestId("home-project-request-error");
    expect(lockedCard.textContent).toContain("프로젝트 담당자 요청을 전달하지 못했어요");
    expect(lockedCard.textContent).not.toContain("프로젝트 담당자 프로젝트 담당자");
    expect(lockedCard.textContent).not.toMatch(/오케스트레이터|\bPM\b/);
    unmount();

    const baseClient = createMockClient();
    const sendRoleMessage = vi.fn(async () => ({
      sessionId: "orch-normal-1",
      status: "sent" as const,
    }));
    const sendHomeProjectRequest = vi.fn();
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
        send: sendRoleMessage,
        sendHomeProjectRequest,
      },
    };
    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );
    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    expect(
      Array.from(select.options).some((opt) => opt.textContent?.includes("프로젝트 담당자")),
    ).toBe(true);
    expect(Array.from(select.options).some((opt) => /\bPM\b/.test(opt.textContent ?? ""))).toBe(
      false,
    );
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "일반 홈 질문" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendRoleMessage).toHaveBeenCalledTimes(1));
    expect(sendHomeProjectRequest).not.toHaveBeenCalled();
  });

  it("suppresses duplicate error toast when inline home-project-request-error renders and avoids duplicate header read-only-badge (#1118)", async () => {
    const toastErrorSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockRejectedValueOnce(new ApiRequestError(403, "forbidden", "Read-only mobile scope"));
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
      },
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => <div>Home empty</div>} />,
      client,
    );

    const select = (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
    expect(screen.queryByTestId("read-only-badge")).toBeNull();
    expect(screen.getAllByTestId("execution-location-bar")).toHaveLength(1);

    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(select, { target: { value: "p-storefront" } });
    fireEvent.change(box, { target: { value: "읽기 전용 중복 토스트 점검" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const errCard = await screen.findByTestId("home-project-request-error");
    expect(errCard.getAttribute("data-error-code")).toBe("forbidden");
    expect(toastErrorSpy).not.toHaveBeenCalled();
  });
});
