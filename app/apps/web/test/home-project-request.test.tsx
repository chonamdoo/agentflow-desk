import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE,
  useHomeProjectRequestController,
} from "@/components/orchestration/home-project-request-controller";
import { RoleChat, roleDraftKey } from "@/components/orchestration/role-chat";
import { HomeProjectRequestCard } from "@/components/ui/design-system";
import type { HomeProjectRequestInput, HomeProjectRequestResult } from "@/lib/api/feature-apis";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  useLocaleStore.setState({ language: "en" });
});

async function openHomeTargetSelect(
  box: HTMLTextAreaElement,
  command: "/pm" | "/project" = "/pm",
): Promise<HTMLSelectElement> {
  fireEvent.change(box, { target: { value: command } });
  return (await screen.findByTestId("home-project-target-select")) as HTMLSelectElement;
}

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

function ReadOnlyLatchHarness({
  onResult,
  onIntercept,
}: {
  onResult: (outcome: { ok: boolean; code: string | null }) => void;
  onIntercept: (
    decision: ReturnType<ReturnType<typeof useHomeProjectRequestController>["checkIntercept"]>,
  ) => void;
}) {
  const ctrl = useHomeProjectRequestController(roleDraftKey("orchestrator", null));
  const submit = (text: string) => {
    void ctrl
      .sendTargeted({ text, attachments: [] })
      .then(() => onResult({ ok: true, code: null }))
      .catch((error: unknown) =>
        onResult({
          ok: false,
          code: error instanceof ApiRequestError ? error.code : null,
        }),
      );
  };
  return (
    <div>
      <span data-testid="ro-ready">
        {String(ctrl.projects.some((p) => p.id === "p-storefront"))}
      </span>
      <span data-testid="ro-selected">{ctrl.selectedProjectId ?? ""}</span>
      <span data-testid="ro-locked">{String(ctrl.isLocked)}</span>
      <span data-testid="ro-phase">{ctrl.state.phase}</span>
      <span data-testid="ro-error-code">
        {ctrl.state.phase === "error" ? (ctrl.state.errorCode ?? "") : ""}
      </span>
      <span data-testid="ro-content">
        {ctrl.state.phase === "error" || ctrl.state.phase === "delivered" ? ctrl.state.content : ""}
      </span>
      <button
        type="button"
        data-testid="ro-select"
        onClick={() => ctrl.setSelectedProjectId("p-storefront")}
      />
      <button
        type="button"
        data-testid="ro-check"
        onClick={() =>
          onIntercept(ctrl.checkIntercept({ text: "두 번째 새 요청", attachments: [] }))
        }
      />
      <button
        type="button"
        data-testid="ro-send-1"
        onClick={() => submit("첫 번째 읽기 전용 요청")}
      />
      <button type="button" data-testid="ro-send-2" onClick={() => submit("두 번째 새 요청")} />
    </div>
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
  useLocaleStore.setState({ language: "en" });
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

    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const select = await openHomeTargetSelect(box);
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");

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
    const firstInput = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const picker = await openHomeTargetSelect(firstInput);
    fireEvent.change(picker, { target: { value: "p-storefront" } });
    expect(firstInput.value).toBe("");
    fireEvent.change(firstInput, {
      target: { value: "Check this release" },
    });
    first.unmount();
    const second = renderWithClient(view, {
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
    await waitFor(() => {
      expect(second.queryClient.getQueryData(["snapshot"])).toBeDefined();
    });
    const restoredPicker = await screen.findByTestId("home-project-target-picker");
    expect(restoredPicker.getAttribute("data-selected")).toBe("true");
    expect(screen.getByTestId("home-project-target-label").textContent).toBe(
      "Choose project again",
    );
    expect(screen.getByTestId("home-project-target-clear")).toBeTruthy();
    const input = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect((await screen.findByTestId("home-project-request-error")).textContent).toContain(
      "대상을 다시 선택",
    );
    expect(send).not.toHaveBeenCalled();
    expect(sendHomeProjectRequest).not.toHaveBeenCalled();
    expect((input as HTMLTextAreaElement).value).toBe("Check this release");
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

    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const select = await openHomeTargetSelect(box);
    const sameQuestion = "현재 상태 브리핑해줘";
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");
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

    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const select = await openHomeTargetSelect(box);
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");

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

  it("latches readOnlyDenied after 403 forbidden and blocks a new recipient-bound submission in the same auth epoch with zero writes", async () => {
    const baseClient = createMockClient();
    const sendHomeProjectRequest = vi
      .fn<(req: HomeProjectRequestInput) => Promise<HomeProjectRequestResult>>()
      .mockRejectedValueOnce(new ApiRequestError(403, "forbidden", "Read-only session"))
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "hb-readonly-bypass",
        homeMessageId: "hm-readonly-bypass",
        projectId: "p-storefront",
        sessionId: "sess-pm-readonly-bypass",
        wake: { provenance: "user" },
      });
    const sendOrchestrator = vi.fn(baseClient.orchestration.send);
    const confirmHomeProjectRequest = vi.fn(baseClient.orchestration.confirmHomeProjectRequest);
    const onResult = vi.fn();
    const onIntercept = vi.fn();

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
        confirmHomeProjectRequest,
      },
    };

    renderWithClient(
      <ReadOnlyLatchHarness onResult={onResult} onIntercept={onIntercept} />,
      client,
    );

    await waitFor(() => {
      expect(screen.getByTestId("ro-ready").textContent).toBe("true");
    });
    expect(screen.getByTestId("ro-locked").textContent).toBe("false");

    fireEvent.click(screen.getByTestId("ro-select"));
    await waitFor(() => {
      expect(screen.getByTestId("ro-selected").textContent).toBe("p-storefront");
    });

    fireEvent.click(screen.getByTestId("ro-send-1"));
    await waitFor(() => expect(onResult).toHaveBeenCalledTimes(1));
    expect(onResult).toHaveBeenNthCalledWith(1, { ok: false, code: "forbidden" });
    expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1);
    expect(sendHomeProjectRequest.mock.calls[0]?.[0]).toMatchObject({
      targetProjectId: "p-storefront",
      content: "첫 번째 읽기 전용 요청",
    });
    await waitFor(() => {
      expect(screen.getByTestId("ro-locked").textContent).toBe("true");
    });
    expect(screen.getByTestId("ro-phase").textContent).toBe("error");
    expect(screen.getByTestId("ro-error-code").textContent).toBe("forbidden");
    expect(screen.getByTestId("ro-content").textContent).toBe("첫 번째 읽기 전용 요청");

    fireEvent.click(screen.getByTestId("ro-check"));
    expect(onIntercept).toHaveBeenCalledTimes(1);
    expect(onIntercept).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: "blocked",
        content: "두 번째 새 요청",
      }),
    );

    fireEvent.click(screen.getByTestId("ro-send-2"));
    await waitFor(() => expect(onResult).toHaveBeenCalledTimes(2));
    expect(onResult).toHaveBeenNthCalledWith(2, { ok: false, code: "forbidden" });
    expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1);
    expect(sendOrchestrator).not.toHaveBeenCalled();
    expect(confirmHomeProjectRequest).not.toHaveBeenCalled();
    expect(screen.getByTestId("ro-locked").textContent).toBe("true");
    expect(screen.getByTestId("ro-phase").textContent).toBe("error");
    expect(screen.getByTestId("ro-error-code").textContent).toBe("forbidden");
    expect(screen.getByTestId("ro-content").textContent).toBe("두 번째 새 요청");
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

    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const select = await openHomeTargetSelect(box);
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");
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

    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const select = await openHomeTargetSelect(box);
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");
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

    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const select = await openHomeTargetSelect(box);
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");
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

  it("consumes only exact /pm or /project trigger, preserves attachments and non-trigger text, and restores picker for bound drafts (#2241)", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const orchSession = baseSnap.sessions.find((s) => s.role === "orchestrator" && !s.archivedAt);
    if (!orchSession) throw new Error("expected active orchestrator session");
    const emptyClient = {
      ...baseClient,
      getSnapshot: async () => {
        const s = await baseClient.getSnapshot();
        return {
          ...s,
          sessions: s.sessions.filter((x) => x.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    for (const [mode, client, withRouter, draftKey] of [
      ["empty", emptyClient, false, roleDraftKey("orchestrator", null)],
      ["ongoing", baseClient, true, orchSession.id],
    ] as const) {
      useComposerStore.setState({ drafts: {} });
      useLocaleStore.setState({ language: "en" });
      const view = renderWithClient(
        <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
        client,
        { withRouter },
      );

      await waitFor(() => {
        expect(view.queryClient.getQueryData(["snapshot"])).toBeDefined();
      });
      const box = (
        mode === "ongoing"
          ? await screen.findByRole("combobox", { name: "Message" })
          : await screen.findByRole("textbox", { name: "Message" })
      ) as HTMLTextAreaElement;

      act(() => {
        useComposerStore.getState().addAttachments(draftKey, [
          {
            id: "att-keep-1",
            type: "image",
            mediaType: "image/png",
            name: "keep.png",
            data: "AAAA",
            previewUrl: "data:image/png;base64,AAAA",
          },
        ]);
      });
      const select = await openHomeTargetSelect(box, "/pm");
      fireEvent.change(select, { target: { value: "p-storefront" } });
      expect(box.value).toBe("");
      expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
      expect(getDraft(useComposerStore.getState(), draftKey).recipient?.id).toBe("p-storefront");

      act(() => {
        useComposerStore.getState().removeAttachment(draftKey, "att-keep-1");
      });
      fireEvent.change(box, { target: { value: "Keep this draft text" } });
      fireEvent.change(select, { target: { value: "p-billing" } });
      expect(box.value).toBe("Keep this draft text");
      expect(select.value).toBe("p-billing");
      expect(getDraft(useComposerStore.getState(), draftKey).recipient?.id).toBe("p-billing");

      view.unmount();

      const restored = renderWithClient(
        <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
        client,
        { withRouter },
      );
      await waitFor(() => {
        expect(restored.queryClient.getQueryData(["snapshot"])).toBeDefined();
      });
      const restoredBox = (
        mode === "ongoing"
          ? await screen.findByRole("combobox", { name: "Message" })
          : await screen.findByRole("textbox", { name: "Message" })
      ) as HTMLTextAreaElement;
      const restoredPicker = await screen.findByTestId("home-project-target-picker");
      const restoredSelect = screen.getByTestId("home-project-target-select") as HTMLSelectElement;
      expect(restoredPicker.getAttribute("data-selected")).toBe("true");
      expect(restoredSelect.value).toBe("p-billing");
      expect(screen.getByTestId("home-project-target-label").textContent).toBe("Billing API");
      expect(restoredBox.value).toBe("Keep this draft text");

      fireEvent.click(screen.getByTestId("home-project-target-clear"));
      expect(screen.queryByTestId("home-project-target-picker")).toBeNull();
      expect(restoredBox.value).toBe("Keep this draft text");

      await openHomeTargetSelect(restoredBox, "/project");
      expect(screen.getByTestId("home-project-target-picker")).toBeTruthy();

      restored.unmount();
    }
  });
});

function buildAmbiguousA2UiSurface(
  title: string,
  options: Array<{ id: string; title: string; subtitle?: string }>,
): Record<string, unknown> {
  const rowComponents = options.flatMap((opt) => {
    const colChildren = opt.subtitle ? [`t_${opt.id}`, `s_${opt.id}`] : [`t_${opt.id}`];
    return [
      { id: opt.id, component: "Row", children: [`c_${opt.id}`, `pick_${opt.id}`] },
      { id: `c_${opt.id}`, component: "Column", children: colChildren },
      { id: `t_${opt.id}`, component: "Text", text: opt.title },
      ...(opt.subtitle ? [{ id: `s_${opt.id}`, component: "Text", text: opt.subtitle }] : []),
      {
        id: `pick_${opt.id}`,
        component: "ChoicePicker",
        optionId: opt.id,
        value: { "@path": "/selectedChoice" },
      },
    ];
  });
  return {
    catalogId: "agentflow.a2ui.v1",
    root: "root",
    dataModel: {
      title,
      selectedChoice: "",
      unverified: [],
      unverifiedText: "",
      recommendationText: "",
    },
    components: [
      { id: "root", component: "Card", child: "col" },
      {
        id: "col",
        component: "Column",
        children: ["title", "list", "unv_head", "unv_list", "rec", "confirm"],
      },
      { id: "title", component: "Text", text: { "@path": "/title" } },
      { id: "list", component: "List", children: options.map((opt) => opt.id) },
      ...rowComponents,
      {
        id: "unv_head",
        component: "Text",
        text: {
          "@call": "if",
          args: Object.fromEntries([
            [
              "condition",
              { "@call": "length", args: { value: { "@path": "/unverified" }, min: 1 } },
            ],
            [`th${"en"}`, "[미확인]"],
            ["else", ""],
          ]),
        },
      },
      {
        id: "unv_list",
        component: "Text",
        text: {
          "@call": "formatString",
          args: { value: `${"$"}{/unverifiedText}` },
        },
      },
      { id: "rec", component: "Text", text: { "@path": "/recommendationText" } },
      {
        id: "confirm",
        component: "Button",
        label: "선택",
        enabled: {
          "@call": "required",
          args: { value: { "@path": "/selectedChoice" } },
        },
        action: {
          event: {
            name: "choice.submit",
            context: { selected: { "@path": "/selectedChoice" } },
          },
        },
      },
    ],
  };
}

function createHomeWireClient(opts?: {
  mapProjects?: (
    projects: Awaited<ReturnType<ReturnType<typeof createMockClient>["getSnapshot"]>>["projects"],
  ) => Awaited<ReturnType<ReturnType<typeof createMockClient>["getSnapshot"]>>["projects"];
}) {
  const baseClient = createMockClient();
  const httpOrch = httpOrchestrationApi(createFetcher("http://127.0.0.1:4321", () => {}));
  const sendOrchestrator = vi.fn(async () => ({
    sessionId: "orch-global-1",
    status: "sent" as const,
  }));
  return {
    sendOrchestrator,
    client: {
      ...baseClient,
      getSnapshot: async () => {
        const s = await baseClient.getSnapshot();
        return {
          ...s,
          projects: opts?.mapProjects ? opts.mapProjects(s.projects) : s.projects,
          sessions: s.sessions.filter((x) => x.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
      orchestration: {
        ...baseClient.orchestration,
        send: sendOrchestrator,
        sendHomeProjectRequest: httpOrch.sendHomeProjectRequest,
        confirmHomeProjectRequest: httpOrch.confirmHomeProjectRequest,
      },
    },
  };
}

describe("Home ambiguous_project_target A2UI Express CoreChoiceSurface (#2244)", () => {
  it("selects same-title candidate by cand_1 option ID, sends zero confirm before click, confirms once, and routes next generic question to global", async () => {
    const confirmCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        if (url.endsWith("/confirm")) {
          confirmCalls.push({ url, body });
          return new Response(
            JSON.stringify({
              kind: "delivered",
              bindingId: "hb-same-1",
              homeMessageId: "hm-same-1",
              projectId: String(body.targetProjectId),
              sessionId: "sess-pm-dup-b",
              wake: { provenance: "user" },
            }),
            { status: 200 },
          );
        }
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-same-1",
            homeMessageId: "hm-same-1",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-dup-a", name: "SharedApp", targetEpoch: "ep-a" },
              { projectId: "p-dup-b", name: "SharedApp", targetEpoch: "ep-b" },
            ],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface(
              "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요.",
              [
                { id: "cand_0", title: "SharedApp", subtitle: "p-dup-a" },
                { id: "cand_1", title: "SharedApp", subtitle: "p-dup-b" },
              ],
            ),
          }),
          { status: 200 },
        );
      }),
    );

    const { client, sendOrchestrator } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm SharedApp 배포 상태 확인" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("home-project-ambiguity-card");
    expect(card.querySelector('[data-genui-kind="choice_list"]')).toBeTruthy();
    const opt0 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const opt1 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_1"] button',
    ) as HTMLButtonElement;
    const confirmBtn = card.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    expect(opt0).toBeTruthy();
    expect(opt1).toBeTruthy();
    expect(confirmBtn.disabled).toBe(true);
    expect(confirmCalls).toHaveLength(0);

    fireEvent.click(opt1);
    expect(opt1.getAttribute("aria-pressed")).toBe("true");
    expect(confirmBtn.disabled).toBe(false);
    expect(confirmCalls).toHaveLength(0);

    fireEvent.click(confirmBtn);
    await waitFor(() => expect(confirmCalls).toHaveLength(1));
    expect(confirmCalls[0]).toEqual({
      url: "http://127.0.0.1:4321/api/orchestration/home/project-request/hb-same-1/confirm",
      body: {
        content: "배포 상태 확인",
        targetProjectId: "p-dup-b",
        targetEpoch: "ep-b",
      },
    });
    const delivered = await screen.findByTestId("home-project-request-delivered");
    expect(delivered.getAttribute("data-project-id")).toBe("p-dup-b");
    expect(screen.queryByTestId("home-project-ambiguity-card")).toBeNull();

    fireEvent.change(box, { target: { value: "전체 프로젝트 요약 알려줘" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendOrchestrator).toHaveBeenCalledTimes(1));
    expect(confirmCalls).toHaveLength(1);
  });

  it("retains legacy fallback when a2ui is omitted and fails closed on malformed or unmapped present a2ui without positional relabeling", async () => {
    const confirmCalls: string[] = [];
    const responses = [
      {
        kind: "ambiguous_project_target",
        bindingId: "hb-legacy-1",
        homeMessageId: "hm-legacy-1",
        reason: "no_match",
        candidates: [{ projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-1" }],
        wakes: 0,
      },
      {
        kind: "ambiguous_project_target",
        bindingId: "hb-malformed-1",
        homeMessageId: "hm-malformed-1",
        reason: "multiple_matches",
        candidates: [
          { projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-1" },
          { projectId: "p-billing", name: "Billing", targetEpoch: "ep-2" },
        ],
        wakes: 0,
        a2ui: {
          catalogId: "unknown.catalog.v9",
          root: "root",
          components: [],
        },
      },
      {
        kind: "ambiguous_project_target",
        bindingId: "hb-unmapped-1",
        homeMessageId: "hm-unmapped-1",
        reason: "multiple_matches",
        candidates: [{ projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-1" }],
        wakes: 0,
        a2ui: buildAmbiguousA2UiSurface("잘못된 후보 키", [
          { id: "opt_0", title: "Storefront" },
          { id: "cand_9", title: "Billing" },
        ]),
      },
    ];
    let idx = 0;
    const fetchSpy = vi.fn(async (url: string) => {
      if (url.endsWith("/confirm")) {
        confirmCalls.push(url);
        return new Response(
          JSON.stringify({
            kind: "delivered",
            bindingId: "hb-legacy-1",
            homeMessageId: "hm-legacy-1",
            projectId: "p-storefront",
            sessionId: "sess-pm-legacy",
          }),
          { status: 200 },
        );
      }
      const payload = responses[idx++];
      return new Response(JSON.stringify(payload), { status: 200 });
    });
    vi.stubGlobal("fetch", fetchSpy);

    const { client, sendOrchestrator } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });

    fireEvent.change(box, { target: { value: "/pm old Legacy request" } });
    fireEvent.keyDown(box, { key: "Enter" });
    const legacyCard = await screen.findByTestId("home-project-ambiguity-card");
    expect(legacyCard.querySelector('[data-genui-kind="choice_list"]')).toBeNull();
    expect(screen.getByTestId("home-project-candidate-p-storefront")).toBeTruthy();

    fireEvent.change(box, { target: { value: "/pm bad Malformed surface" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(fetchSpy).toHaveBeenCalledTimes(2));
    await waitFor(() => {
      expect(
        screen.queryByTestId("home-project-ambiguity-card") ??
          screen.queryByTestId("home-project-request-error"),
      ).toBeTruthy();
      expect(screen.queryByTestId("home-project-ambiguity-candidates")).toBeNull();
      expect(screen.queryByTestId("home-project-candidate-p-storefront")).toBeNull();
      expect(document.querySelector('[data-slot="genui-choice-confirm"]')).toBeNull();
    });

    fireEvent.change(box, { target: { value: "/pm unmapped Invalid option keys" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(fetchSpy).toHaveBeenCalledTimes(3));
    await waitFor(() => {
      expect(
        screen.queryByTestId("home-project-ambiguity-card") ??
          screen.queryByTestId("home-project-request-error"),
      ).toBeTruthy();
      expect(screen.queryByTestId("home-project-ambiguity-candidates")).toBeNull();
      expect(screen.queryByTestId("home-project-candidate-p-storefront")).toBeNull();
      expect(document.querySelector('[data-slot="genui-choice-confirm"]')).toBeNull();
      expect(document.querySelector('[data-option-id="opt_0"]')).toBeNull();
      expect(document.querySelector('[data-option-id="cand_9"]')).toBeNull();
    });
    expect(screen.queryByTestId("home-project-request-delivered")).toBeNull();
    expect(confirmCalls).toHaveLength(0);
    expect(sendOrchestrator).not.toHaveBeenCalled();
  });

  it("cancels A2UI choice via 선택 취소 after selecting without confirming or waking PM, then sends subsequent ordinary home message", async () => {
    const projectRequestCalls: string[] = [];
    const confirmCalls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/confirm")) {
          confirmCalls.push(url);
          return new Response(
            JSON.stringify({
              kind: "delivered",
              bindingId: "hb-cancel-1",
              homeMessageId: "hm-cancel-1",
              projectId: "p-dup-a",
              sessionId: "sess-pm-dup-a",
            }),
            { status: 200 },
          );
        }
        projectRequestCalls.push(url);
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-cancel-1",
            homeMessageId: "hm-cancel-1",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-dup-a", name: "SharedApp", targetEpoch: "ep-a" },
              { projectId: "p-dup-b", name: "SharedApp", targetEpoch: "ep-b" },
            ],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface(
              "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요.",
              [
                { id: "cand_0", title: "SharedApp", subtitle: "p-dup-a" },
                { id: "cand_1", title: "SharedApp", subtitle: "p-dup-b" },
              ],
            ),
          }),
          { status: 200 },
        );
      }),
    );

    const { client, sendOrchestrator } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm SharedApp 취소할 프로젝트 요청" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("home-project-ambiguity-card");
    expect(card.querySelector('[data-genui-kind="choice_list"]')).toBeTruthy();
    const opt0 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const confirmBtn = card.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    fireEvent.click(opt0);
    expect(opt0.getAttribute("aria-pressed")).toBe("true");
    expect(confirmBtn.disabled).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: "선택 취소" }));
    expect(screen.queryByTestId("home-project-ambiguity-card")).toBeNull();
    expect(screen.queryByTestId("home-project-request-delivered")).toBeNull();
    expect(confirmCalls).toHaveLength(0);
    expect(projectRequestCalls).toHaveLength(1);
    expect(sendOrchestrator).not.toHaveBeenCalled();

    fireEvent.change(box, { target: { value: "취소 후 일반 홈 질문" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(sendOrchestrator).toHaveBeenCalledTimes(1));
    expect(confirmCalls).toHaveLength(0);
    expect(projectRequestCalls).toHaveLength(1);
    expect(screen.queryByTestId("home-project-request-delivered")).toBeNull();
  });

  it("blocks A2UI choice confirm when offline or permission-denied (403 forbidden) with zero unintended sends", async () => {
    const confirmCalls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/confirm")) {
          confirmCalls.push(url);
          return new Response(
            JSON.stringify({ error: { code: "forbidden", message: "Read-only session" } }),
            { status: 403 },
          );
        }
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-guard-1",
            homeMessageId: "hm-guard-1",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-1" },
              { projectId: "p-billing", name: "Billing", targetEpoch: "ep-2" },
            ],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface("프로젝트를 선택해 주세요.", [
              { id: "cand_0", title: "Storefront" },
              { id: "cand_1", title: "Billing" },
            ]),
          }),
          { status: 200 },
        );
      }),
    );

    const { client } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm dup 권한 확인" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("home-project-ambiguity-card");
    const opt0 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const confirmBtn = card.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(true);
    fireEvent.click(opt0);
    expect(opt0.getAttribute("aria-pressed")).toBe("true");
    expect(confirmBtn.disabled).toBe(false);

    act(() => {
      useConnectionStore.setState({ disconnected: true });
    });
    await waitFor(() => {
      const offlineCard = screen.getByTestId("home-project-ambiguity-card");
      const offlineOptions = Array.from(
        offlineCard.querySelectorAll('[data-slot="genui-choice-item"] button'),
      ) as HTMLButtonElement[];
      const offlineConfirmBtn = offlineCard.querySelector(
        '[data-slot="genui-choice-confirm"]',
      ) as HTMLButtonElement | null;
      expect(offlineOptions).toHaveLength(2);
      for (const btn of offlineOptions) {
        expect(btn.disabled).toBe(true);
      }
      expect(offlineConfirmBtn?.disabled).toBe(true);
      const offlineAlert = within(offlineCard).getByRole("alert");
      expect(offlineAlert.textContent?.toLowerCase()).toMatch(/offline|오프라인/);
    });
    const offlineConfirmBtn = screen
      .getByTestId("home-project-ambiguity-card")
      .querySelector('[data-slot="genui-choice-confirm"]') as HTMLButtonElement;
    fireEvent.click(offlineConfirmBtn);
    expect(confirmCalls).toHaveLength(0);

    act(() => {
      useConnectionStore.setState({ disconnected: false });
    });
    await waitFor(() => {
      const onlineCard = screen.getByTestId("home-project-ambiguity-card");
      const onlineOptions = Array.from(
        onlineCard.querySelectorAll('[data-slot="genui-choice-item"] button'),
      ) as HTMLButtonElement[];
      expect(onlineOptions).toHaveLength(2);
      for (const btn of onlineOptions) {
        expect(btn.disabled).toBe(false);
      }
    });
    const onlineCard = screen.getByTestId("home-project-ambiguity-card");
    const onlineOpt0 = onlineCard.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    if (onlineOpt0.getAttribute("aria-pressed") !== "true") {
      fireEvent.click(onlineOpt0);
      expect(onlineOpt0.getAttribute("aria-pressed")).toBe("true");
    }
    await waitFor(() => {
      const currentCard = screen.getByTestId("home-project-ambiguity-card");
      const currentConfirmBtn = currentCard.querySelector(
        '[data-slot="genui-choice-confirm"]',
      ) as HTMLButtonElement | null;
      expect(currentConfirmBtn).toBeTruthy();
      expect(currentConfirmBtn?.disabled).toBe(false);
    });
    const onlineConfirmBtn = screen
      .getByTestId("home-project-ambiguity-card")
      .querySelector('[data-slot="genui-choice-confirm"]') as HTMLButtonElement;
    fireEvent.click(onlineConfirmBtn);

    await waitFor(() => expect(confirmCalls).toHaveLength(1));
    await waitFor(() => {
      const deniedCard = screen.getByTestId("home-project-ambiguity-card");
      const deniedErr = screen.getByTestId("home-project-ambiguity-error");
      expect(deniedErr.textContent).toContain("읽기 전용 권한");
      const deniedOptions = Array.from(
        deniedCard.querySelectorAll('[data-slot="genui-choice-item"] button'),
      ) as HTMLButtonElement[];
      expect(deniedOptions).toHaveLength(2);
      for (const btn of deniedOptions) {
        expect(btn.disabled).toBe(true);
      }
      const deniedConfirmBtn = deniedCard.querySelector(
        '[data-slot="genui-choice-confirm"]',
      ) as HTMLButtonElement | null;
      expect(deniedConfirmBtn).toBeTruthy();
      expect(deniedConfirmBtn?.disabled).toBe(true);
    });
    expect(screen.queryByTestId("home-project-request-delivered")).toBeNull();

    const deniedCard = screen.getByTestId("home-project-ambiguity-card");
    const repeatConfirmBtn = deniedCard.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    fireEvent.click(repeatConfirmBtn);
    expect(confirmCalls).toHaveLength(1);
    expect(screen.getByTestId("home-project-ambiguity-error").textContent).toContain(
      "읽기 전용 권한",
    );

    const dismissBtn = within(deniedCard).getByRole("button", {
      name: "선택 취소",
    }) as HTMLButtonElement;
    expect(dismissBtn.disabled).toBe(false);
    fireEvent.click(dismissBtn);
    expect(screen.queryByTestId("home-project-ambiguity-card")).toBeNull();
    expect(confirmCalls).toHaveLength(1);
  });

  it("guards repeated clicks on A2UI confirm button against double submit", async () => {
    const confirmDeferred = Promise.withResolvers<Response>();
    const confirmCalls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/confirm")) {
          confirmCalls.push(url);
          return confirmDeferred.promise;
        }
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-dbl-1",
            homeMessageId: "hm-dbl-1",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-1" },
              { projectId: "p-billing", name: "Billing", targetEpoch: "ep-2" },
            ],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface("중복 클릭 확인", [
              { id: "cand_0", title: "Storefront" },
              { id: "cand_1", title: "Billing" },
            ]),
          }),
          { status: 200 },
        );
      }),
    );

    const { client } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm dup 중복 클릭 테스트" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("home-project-ambiguity-card");
    const opt0 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const confirmBtn = card.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;

    fireEvent.click(opt0);
    fireEvent.click(confirmBtn);
    fireEvent.click(confirmBtn);

    expect(confirmCalls).toHaveLength(1);
    expect(confirmBtn.disabled).toBe(true);

    confirmDeferred.resolve(
      new Response(
        JSON.stringify({
          kind: "delivered",
          bindingId: "hb-dbl-1",
          homeMessageId: "hm-dbl-1",
          projectId: "p-storefront",
          sessionId: "sess-pm-dbl",
        }),
        { status: 200 },
      ),
    );
    expect(await screen.findByTestId("home-project-request-delivered")).toBeTruthy();
    expect(confirmCalls).toHaveLength(1);
  });

  it("resets stale A2UI selection when replaced by a newer ambiguity card and confirms against the new bindingId", async () => {
    const confirmCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    let sendCount = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        if (url.endsWith("/confirm")) {
          confirmCalls.push({ url, body });
          return new Response(
            JSON.stringify({
              kind: "delivered",
              bindingId: "hb-new-a2ui",
              homeMessageId: "hm-new-a2ui",
              projectId: "p-billing",
              sessionId: "sess-pm-new",
            }),
            { status: 200 },
          );
        }
        sendCount += 1;
        if (sendCount === 1) {
          return new Response(
            JSON.stringify({
              kind: "ambiguous_project_target",
              bindingId: "hb-old-a2ui",
              homeMessageId: "hm-old-a2ui",
              reason: "multiple_matches",
              candidates: [
                { projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-old" },
              ],
              wakes: 0,
              a2ui: buildAmbiguousA2UiSurface("이전 카드", [{ id: "cand_0", title: "Storefront" }]),
            }),
            { status: 200 },
          );
        }
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-new-a2ui",
            homeMessageId: "hm-new-a2ui",
            reason: "multiple_matches",
            candidates: [{ projectId: "p-billing", name: "Billing", targetEpoch: "ep-new" }],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface("새 카드", [{ id: "cand_0", title: "Billing" }]),
          }),
          { status: 200 },
        );
      }),
    );

    const { client } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm old 첫 번째 요청" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const firstCard = await screen.findByTestId("home-project-ambiguity-card");
    const firstOpt = firstCard.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    fireEvent.click(firstOpt);
    expect(firstOpt.getAttribute("aria-pressed")).toBe("true");

    fireEvent.change(box, { target: { value: "/pm new 두 번째 요청" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => {
      const card = screen.getByTestId("home-project-ambiguity-card");
      expect(card.textContent).toContain("Billing");
      const confirmBtn = card.querySelector(
        '[data-slot="genui-choice-confirm"]',
      ) as HTMLButtonElement;
      expect(confirmBtn.disabled).toBe(true);
    });

    const newCard = screen.getByTestId("home-project-ambiguity-card");
    const newOpt = newCard.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const newConfirm = newCard.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    fireEvent.click(newOpt);
    fireEvent.click(newConfirm);

    await waitFor(() => expect(confirmCalls).toHaveLength(1));
    expect(confirmCalls[0]).toEqual({
      url: "http://127.0.0.1:4321/api/orchestration/home/project-request/hb-new-a2ui/confirm",
      body: {
        content: "두 번째 요청",
        targetProjectId: "p-billing",
        targetEpoch: "ep-new",
      },
    });
  });

  it("refuses delivery when a candidate project was deleted and recreated with the same ID and a newer targetEpoch", async () => {
    const confirmCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        if (url.endsWith("/confirm")) {
          confirmCalls.push({ url, body });
          return new Response(
            JSON.stringify({
              error: { code: "target_epoch_mismatch", message: "Target project epoch mismatch" },
            }),
            { status: 409 },
          );
        }
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-recreated-1",
            homeMessageId: "hm-recreated-1",
            reason: "multiple_matches",
            candidates: [
              {
                projectId: "p-storefront",
                name: "Storefront",
                targetEpoch: "2026-12-01T00:00:00Z",
              },
            ],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface("재생성 프로젝트 확인", [
              { id: "cand_0", title: "Storefront" },
            ]),
          }),
          { status: 200 },
        );
      }),
    );

    const { client, sendOrchestrator } = createHomeWireClient({
      mapProjects: (projects) =>
        projects.map((p) =>
          p.id === "p-storefront" ? { ...p, createdAt: "2026-12-20T00:00:00Z" } : p,
        ),
    });
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm Storefront 재생성 검증" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("home-project-ambiguity-card");
    const opt0 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const confirmBtn = card.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    fireEvent.click(opt0);
    fireEvent.click(confirmBtn);

    await waitFor(() => expect(confirmCalls).toHaveLength(1));
    expect(confirmCalls[0]).toEqual({
      url: "http://127.0.0.1:4321/api/orchestration/home/project-request/hb-recreated-1/confirm",
      body: {
        content: "재생성 검증",
        targetProjectId: "p-storefront",
        targetEpoch: "2026-12-01T00:00:00Z",
      },
    });
    expect(confirmCalls[0]?.body.targetEpoch).not.toBe("2026-12-20T00:00:00Z");

    const err = await screen.findByTestId("home-project-ambiguity-error");
    expect(err.textContent).toContain("프로젝트 상태가 바뀌어");
    expect(err.textContent).not.toContain("target_epoch_mismatch");
    expect(screen.queryByTestId("home-project-request-delivered")).toBeNull();
    expect(sendOrchestrator).not.toHaveBeenCalled();
    expect(confirmCalls).toHaveLength(1);
  });

  it("surfaces server-expired 409 binding_not_pending error without silent redirect or reuse", async () => {
    const initialPath = window.location.pathname;
    const projectRequestCalls: string[] = [];
    const confirmCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        if (url.endsWith("/confirm")) {
          confirmCalls.push({ url, body });
          return new Response(
            JSON.stringify({
              error: { code: "binding_not_pending", message: "Binding is no longer pending" },
            }),
            { status: 409 },
          );
        }
        projectRequestCalls.push(url);
        return new Response(
          JSON.stringify({
            kind: "ambiguous_project_target",
            bindingId: "hb-expired-1",
            homeMessageId: "hm-expired-1",
            reason: "multiple_matches",
            candidates: [
              { projectId: "p-storefront", name: "Storefront", targetEpoch: "ep-1" },
              { projectId: "p-billing", name: "Billing", targetEpoch: "ep-2" },
            ],
            wakes: 0,
            a2ui: buildAmbiguousA2UiSurface("만료 바인딩 확인", [
              { id: "cand_0", title: "Storefront" },
              { id: "cand_1", title: "Billing" },
            ]),
          }),
          { status: 200 },
        );
      }),
    );

    const { client, sendOrchestrator } = createHomeWireClient();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client);

    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/pm dup 만료 요청 검증" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("home-project-ambiguity-card");
    const opt0 = card.querySelector(
      '[data-slot="genui-choice-item"][data-option-id="cand_0"] button',
    ) as HTMLButtonElement;
    const confirmBtn = card.querySelector(
      '[data-slot="genui-choice-confirm"]',
    ) as HTMLButtonElement;
    fireEvent.click(opt0);
    fireEvent.click(confirmBtn);

    await waitFor(() => expect(confirmCalls).toHaveLength(1));
    expect(confirmCalls[0]).toEqual({
      url: "http://127.0.0.1:4321/api/orchestration/home/project-request/hb-expired-1/confirm",
      body: {
        content: "만료 요청 검증",
        targetProjectId: "p-storefront",
        targetEpoch: "ep-1",
      },
    });

    const err = await screen.findByTestId("home-project-ambiguity-error");
    expect(err.textContent).toContain("이미 처리된 요청이에요");
    expect(err.textContent).not.toContain("binding_not_pending");
    expect(screen.queryByTestId("home-project-request-delivered")).toBeNull();
    expect(window.location.pathname).toBe(initialPath);
    expect(projectRequestCalls).toHaveLength(1);
    expect(confirmCalls).toHaveLength(1);
    expect(sendOrchestrator).not.toHaveBeenCalled();
  });
});
