import { act, fireEvent, screen, waitFor } from "@testing-library/react";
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
import { createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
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
});
