import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const liveListeners = vi.hoisted(() => new Set<(event: unknown) => void>());

vi.mock("@/lib/realtime", async (original) => ({
  ...(await original<typeof import("@/lib/realtime")>()),
  onLiveEvent: (listener: (event: unknown) => void) => {
    liveListeners.add(listener);
    return () => liveListeners.delete(listener);
  },
}));

const emitLiveEvent = async (event: unknown) => {
  await act(async () => {
    for (const listener of liveListeners) {
      listener(event);
    }
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
};

beforeEach(() => {
  liveListeners.clear();
  useLocaleStore.getState().setLanguage("ko");
  useConnectionStore.setState({
    socket: "open",
    disconnected: false,
    connectionPeriod: 0,
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("Workflow delegation progress & verification UI (#2338)", () => {
  it("hides ai and review steps even when delegation capability is available and blocks running unsupported definitions", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (url.pathname === "/api/bots/bot-1/workflows") {
        return Response.json({
          workflows: [
            {
              workflowId: "wf_ai_legacy",
              botId: "bot-1",
              version: 1,
              definitionSha256: "a".repeat(64),
              name: "Legacy AI Flow",
              description: "",
              enabled: true,
              trigger: { type: "manual" },
              skillIds: [],
              definition: {
                workflowId: "wf_ai_legacy",
                version: 1,
                botId: "bot-1",
                steps: [
                  {
                    kind: "ai",
                    stepName: "ai_1",
                    goalPrompt: "summarize",
                    inputStateKeys: [],
                    outputKey: "out",
                  },
                ],
              },
              createdAt: 1,
              updatedAt: 1,
            },
          ],
        });
      }
      return Response.json({ workflows: [] });
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    const runBtn = (await screen.findByTestId("workflow-run-wf_ai_legacy")) as HTMLButtonElement;
    expect(runBtn.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    await waitFor(() => {
      const select = screen.getByTestId("workflow-add-step-kind") as HTMLSelectElement;
      const values = Array.from(select.options).map((opt) => opt.value);
      expect(values).toContain("delegate_af");
      expect(values).not.toContain("ai");
      expect(values).not.toContain("review");
    });

    fireEvent.change(screen.getByTestId("workflow-add-step-kind"), {
      target: { value: "delegate_af" },
    });
    fireEvent.click(screen.getByTestId("workflow-add-step-btn"));
    expect(screen.getByTestId("workflow-delegate-repo-select")).toBeTruthy();
  });

  it("shows non-done progress right after approval, distinguishes verification pending, and transitions to verified SUCCEEDED via SSE", async () => {
    let runSnapshot: Record<string, unknown> = {
      workflowRunId: "wfr_del_1",
      workflowId: "wf_del",
      definitionVersion: 1,
      botId: "bot-1",
      status: "WAITING_HANDOFF",
      stepCount: 1,
      completedSteps: 0,
      currentStepIndex: 0,
      updatedAt: 100,
    };
    let stepsSnapshot: Record<string, unknown>[] = [];
    let handoffsSnapshot: Record<string, unknown>[] = [
      {
        handoffId: "ho_del_1",
        workflowRunId: "wfr_del_1",
        stepIndex: 0,
        generation: 2,
        kind: "delegate_af",
        goalJson: "{}",
        deadlineAt: 999999,
        state: "dispatched",
        resultJson: null,
      },
    ];
    const handoffRequests: Array<{ url: string; body: Record<string, unknown> }> = [];
    const runListUrls: string[] = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "GET") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/bots/workflows" && method === "GET") {
        runListUrls.push(url.toString());
        return Response.json({ workflows: [runSnapshot] });
      }
      if (url.pathname === "/api/bots/workflows/wfr_del_1/steps" && method === "GET") {
        return Response.json({
          workflowRun: runSnapshot,
          steps: stepsSnapshot,
          handoffs: handoffsSnapshot,
        });
      }
      if (
        url.pathname === "/api/bots/workflows/wfr_del_1/handoffs/ho_del_1/complete" &&
        method === "POST"
      ) {
        handoffRequests.push({
          url: url.toString(),
          body: JSON.parse(String(init?.body)) as Record<string, unknown>,
        });
        runSnapshot = {
          ...runSnapshot,
          status: "RUNNING",
          completedSteps: 0,
          currentStepIndex: 0,
          delegation: {
            stepIndex: 0,
            generation: 2,
            delegationStatus: "PENDING",
            verificationPending: false,
          },
          verifiedStepIndexes: [],
        };
        handoffsSnapshot = [{ ...handoffsSnapshot[0], state: "consumed" }];
        return Response.json({ workflowRun: runSnapshot });
      }
      return Response.json({});
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);

    const initialBadge = await screen.findByTestId("workflow-run-badge-wfr_del_1");
    expect(initialBadge.getAttribute("data-tone")).toBe("needs");
    expect(initialBadge.textContent).toContain("승인 대기");
    expect(runListUrls[0]).toContain("includeDelegation=1");

    fireEvent.click(screen.getByRole("button", { name: "단계 보기" }));
    const approveBtn = await screen.findByTestId("handoff-approve-ho_del_1");
    fireEvent.click(approveBtn);

    await waitFor(() => {
      const badge = screen.getByTestId("workflow-run-badge-wfr_del_1");
      expect(badge.getAttribute("data-tone")).toBe("running");
      expect(badge.getAttribute("data-tone")).not.toBe("done");
      expect(badge.textContent).toContain("코딩 위임 제출 준비");
    });
    expect(screen.getByTestId("workflow-run-row-wfr_del_1").textContent).toContain("(0/1)");
    expect(handoffRequests).toHaveLength(1);
    expect(handoffRequests[0]?.url).toContain("includeDelegation=1");
    expect(handoffRequests[0]?.body).toEqual({
      output: { approved: true, generation: 2 },
    });

    runSnapshot = {
      ...runSnapshot,
      status: "RUNNING",
      completedSteps: 0,
      delegation: {
        stepIndex: 0,
        generation: 2,
        delegationStatus: "RUNNING",
        afRunId: "af_run_99",
        verificationPending: true,
      },
      verifiedStepIndexes: [],
    };
    await emitLiveEvent({
      type: "bot.workflow_updated",
      payload: {
        workflowId: "wf_del",
        botId: "bot-1",
        runId: "wfr_del_1",
        state: "RUNNING",
        updatedAt: 200,
      },
    });
    await waitFor(() => {
      const badge = screen.getByTestId("workflow-run-badge-wfr_del_1");
      expect(badge.getAttribute("data-tone")).toBe("needs");
      expect(badge.textContent).toContain("코딩 완료 검증 대기");
    });
    expect(screen.getByTestId("workflow-run-row-wfr_del_1").textContent).toContain("(0/1)");
    expect(screen.getByTestId("workflow-delegation-status").textContent).toContain("af_run_99");

    runSnapshot = {
      ...runSnapshot,
      status: "SUCCEEDED",
      completedSteps: 1,
      currentStepIndex: 1,
      delegation: undefined,
      verifiedStepIndexes: [0],
    };
    stepsSnapshot = [
      {
        stepIndex: 0,
        attempt: 1,
        kind: "delegate_af",
        status: "succeeded",
        llmCalls: 0,
        outputJson: "{}",
        startedAt: 100,
        endedAt: 300,
      },
    ];
    await emitLiveEvent({
      type: "bot.workflow_updated",
      payload: {
        workflowId: "wf_del",
        botId: "bot-1",
        runId: "wfr_del_1",
        state: "SUCCEEDED",
        updatedAt: 300,
      },
    });
    await waitFor(() => {
      const badge = screen.getByTestId("workflow-run-badge-wfr_del_1");
      expect(badge.getAttribute("data-tone")).toBe("done");
      expect(badge.textContent).toContain("코딩 검증 완료");
    });
    expect(screen.getByTestId("workflow-run-row-wfr_del_1").textContent).toContain("(1/1)");
  });

  it("distinguishes legacy unverified SUCCEEDED (missing verifiedStepIndexes) and partial verifiedStepIndexes from fully verified SUCCEEDED", async () => {
    const partialRun = {
      workflowRunId: "wfr_partial",
      workflowId: "wf_del",
      definitionVersion: 1,
      botId: "bot-1",
      status: "SUCCEEDED",
      stepCount: 2,
      completedSteps: 2,
      currentStepIndex: 2,
      updatedAt: 100,
      verifiedStepIndexes: [0],
    };
    const legacyRun = {
      workflowRunId: "wfr_legacy_missing",
      workflowId: "wf_del",
      definitionVersion: 1,
      botId: "bot-1",
      status: "SUCCEEDED",
      stepCount: 1,
      completedSteps: 1,
      currentStepIndex: 1,
      updatedAt: 90,
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (url.pathname === "/api/bots/bot-1/workflows") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/bots/workflows") {
        return Response.json({ workflows: [partialRun, legacyRun] });
      }
      if (url.pathname === "/api/bots/workflows/wfr_partial/steps") {
        return Response.json({
          workflowRun: partialRun,
          steps: [
            {
              stepIndex: 0,
              attempt: 1,
              kind: "delegate_af",
              status: "succeeded",
              llmCalls: 0,
              outputJson: "{}",
              startedAt: 1,
              endedAt: 2,
            },
            {
              stepIndex: 1,
              attempt: 1,
              kind: "delegate_af",
              status: "succeeded",
              llmCalls: 0,
              outputJson: "{}",
              startedAt: 3,
              endedAt: 4,
            },
          ],
          handoffs: [],
        });
      }
      if (url.pathname === "/api/bots/workflows/wfr_legacy_missing/steps") {
        return Response.json({
          workflowRun: legacyRun,
          steps: [
            {
              stepIndex: 0,
              attempt: 1,
              kind: "delegate_af",
              status: "succeeded",
              llmCalls: 0,
              outputJson: "{}",
              startedAt: 1,
              endedAt: 2,
            },
          ],
          handoffs: [],
        });
      }
      return Response.json({});
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    const partialRow = await screen.findByTestId("workflow-run-row-wfr_partial");
    fireEvent.click(partialRow.querySelector("button") as HTMLButtonElement);
    await waitFor(() => {
      const badge = screen.getByTestId("workflow-run-badge-wfr_partial");
      expect(badge.getAttribute("data-tone")).toBe("needs");
      expect(badge.textContent).toContain("기록상 완료 · 코딩 검증 미확인");
    });

    const legacyRow = screen.getByTestId("workflow-run-row-wfr_legacy_missing");
    fireEvent.click(legacyRow.querySelector("button") as HTMLButtonElement);
    await waitFor(() => {
      const badge = screen.getByTestId("workflow-run-badge-wfr_legacy_missing");
      expect(badge.getAttribute("data-tone")).toBe("needs");
      expect(badge.textContent).toContain("기록상 완료 · 코딩 검증 미확인");
    });
  });

  it("ignores other bot events, coalesces bursts, and recovers latest state on reconnect", async () => {
    let runsFetchCount = 0;
    let currentStatus = "RUNNING";
    let currentReason: string | undefined;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (url.pathname === "/api/bots/bot-1/workflows") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/bots/workflows") {
        runsFetchCount += 1;
        return Response.json({
          workflows: [
            {
              workflowRunId: "wfr_live",
              workflowId: "wf_live",
              definitionVersion: 1,
              botId: "bot-1",
              status: currentStatus,
              stepCount: 1,
              completedSteps: 0,
              currentStepIndex: 0,
              updatedAt: 100,
              delegation:
                currentStatus === "NEEDS_YOU"
                  ? {
                      stepIndex: 0,
                      generation: 1,
                      delegationStatus: "NEEDS_YOU",
                      verificationPending: false,
                      reason: currentReason,
                    }
                  : undefined,
            },
          ],
        });
      }
      return Response.json({});
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    await screen.findByTestId("workflow-run-badge-wfr_live");
    const baseline = runsFetchCount;

    await emitLiveEvent({
      type: "bot.workflow_updated",
      payload: {
        workflowId: "wf_other",
        botId: "bot-2",
        runId: "wfr_other",
        state: "RUNNING",
        updatedAt: 101,
      },
    });
    expect(runsFetchCount).toBe(baseline);

    await act(async () => {
      for (const listener of liveListeners) {
        listener({
          type: "bot.workflow_updated",
          payload: {
            workflowId: "wf_live",
            botId: "bot-1",
            runId: "wfr_live",
            state: "RUNNING",
            updatedAt: 102,
          },
        });
        listener({
          type: "bot.workflow_updated",
          payload: {
            workflowId: "wf_live",
            botId: "bot-1",
            runId: "wfr_live",
            state: "RUNNING",
            updatedAt: 103,
          },
        });
        listener({
          type: "bot.workflow_updated",
          payload: {
            workflowId: "wf_live",
            botId: "bot-1",
            runId: "wfr_live",
            state: "RUNNING",
            updatedAt: 104,
          },
        });
      }
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(runsFetchCount).toBe(baseline + 1);

    currentStatus = "NEEDS_YOU";
    currentReason = "observation_unavailable";
    await act(async () => {
      useConnectionStore.getState().setSocket("closed");
      useConnectionStore.getState().setSocket("open");
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    await waitFor(() => {
      const badge = screen.getByTestId("workflow-run-badge-wfr_live");
      expect(badge.getAttribute("data-tone")).toBe("needs");
      expect(badge.textContent).toContain("확인 필요");
    });
    expect(runsFetchCount).toBe(baseline + 2);
  });
});
